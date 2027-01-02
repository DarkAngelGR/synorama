//! Weather, lyrics, the user's calendar and news of a newer version. What is ever sent: the rough
//! position of the town typed in for the weather; the title, artist and length of a song while its
//! lyrics page is open; the calendar link, to the server it belongs to; and once a day a question to
//! GitHub for the newest version. No account, no identifier, nothing about this PC.
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Data::Json::*;
use windows::Win32::Foundation::*;
use crate::calendar::{self, Agenda, Reading, Wall};
use crate::install::{is_newer, numbers, VERSION};
use crate::web::{self, encode, Url};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Town {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Clone, Default, Debug)]
pub struct Day {
    /// 0 = Sunday
    pub weekday: usize,
    pub code: u32,
    pub high: f64,
    pub low: f64,
}

/// Always in Celsius and km/h; converted when shown.
#[derive(Clone, Default, Debug)]
pub struct Weather {
    pub now: f64,
    pub feels: f64,
    pub wind: f64,
    pub code: u32,
    pub daylight: bool,
    pub rain: f64,
    pub days: Vec<Day>,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub enum Lyrics {
    #[default]
    Nothing,
    Looking,
    Missing,
    Instrumental,
    /// The lookup itself failed, so it is worth trying again.
    Offline,
    Plain(Vec<String>),
    Timed(Vec<(f64, String)>),
}

/// Where Synorama comes from.
pub const PAGE: &str = "https://github.com/DarkAngelGR/synorama";
const PARTIAL_CALENDAR: &str = "Some calendar events were left out";

enum Ask {
    Find(String),
    Forecast(Town),
    Calendar(String, Wall),
    Newest,
}

enum Answer {
    Town(Town),
    Weather(Weather),
    Trouble(&'static str),
    Lyrics(String, Lyrics),
    Calendar(String, std::result::Result<Reading, &'static str>),
    Newest(Option<String>),
}

#[derive(Default)]
pub struct Online {
    pub town: Option<Town>,
    pub weather: Option<Weather>,
    pub trouble: &'static str,
    pub fahrenheit: bool,
    pub lyrics_on: bool,
    pub lyrics: Lyrics,
    /// Where the song is, in seconds.
    pub at: f64,
    lyrics_for: String,
    known: HashMap<String, Lyrics>,
    asked: Option<Instant>,
    fetched: Option<Instant>,
    answers: Arc<Mutex<Vec<Answer>>>,
    pub agenda: Agenda,
    calendar_link: String,
    calendar_asked: Option<Instant>,
    /// A newer version than this one, if there is.
    pub newer: Option<String>,
    /// How the last look for a newer version went.
    pub looked: &'static str,
    weather_asks: Option<Sender<Ask>>,
    lyric_asks: Option<Sender<(String, String, f64)>>,
}

fn song_key(title: &str, artist: &str) -> String {
    format!("{title}\n{artist}")
}

impl Online {
    /// `message` is posted to `main` whenever an answer has arrived.
    pub fn start(main: HWND, message: u32, town: Option<Town>, fahrenheit: bool, lyrics_on: bool) -> Online {
        let answers: Arc<Mutex<Vec<Answer>>> = Default::default();
        let main = main.0 as isize;
        let reply = |answers: Arc<Mutex<Vec<Answer>>>| {
            move |a: Answer| {
                if let Ok(mut all) = answers.lock() {
                    all.push(a);
                }
                unsafe {
                    let _ = PostMessageW(Some(HWND(main as _)), message, WPARAM(0), LPARAM(0));
                }
            }
        };
        let (weather_asks, inbox) = channel::<Ask>();
        let tell = reply(answers.clone());
        std::thread::spawn(move || {
            while let Ok(ask) = inbox.recv() {
                let town = match ask {
                    Ask::Calendar(link, now) => {
                        let found = events(&link, now);
                        tell(Answer::Calendar(link, found));
                        continue;
                    }
                    Ask::Newest => {
                        tell(Answer::Newest(newest().ok().flatten()));
                        continue;
                    }
                    Ask::Forecast(town) => Ok(town),
                    Ask::Find(name) => match find_town(&name) {
                        Ok(Some(town)) => {
                            tell(Answer::Town(town.clone()));
                            Ok(town)
                        }
                        Ok(None) => Err("Could not find that town"),
                        Err(_) => Err("Could not reach the weather service"),
                    },
                };
                tell(match town.map(|t| forecast(&t)) {
                    Ok(Ok(w)) => Answer::Weather(w),
                    Ok(Err(_)) => Answer::Trouble("Could not reach the weather service"),
                    Err(why) => Answer::Trouble(why),
                });
            }
        });
        let (lyric_asks, inbox) = channel::<(String, String, f64)>();
        let tell = reply(answers.clone());
        std::thread::spawn(move || {
            while let Ok(mut ask) = inbox.recv() {
                // After skipping through songs, only the last one matters.
                while let Ok(newer) = inbox.try_recv() {
                    ask = newer;
                }
                let (title, artist, length) = ask;
                let found = find_lyrics(&title, &artist, length).unwrap_or(Lyrics::Offline);
                tell(Answer::Lyrics(song_key(&title, &artist), found));
            }
        });
        Online { town, fahrenheit, lyrics_on, answers, weather_asks: Some(weather_asks), lyric_asks: Some(lyric_asks), ..Default::default() }
    }

    /// Takes in what has arrived. True if the town changed and should be saved.
    pub fn collect(&mut self) -> bool {
        let new = self.answers.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default();
        let mut moved = false;
        for answer in new {
            match answer {
                Answer::Town(town) => {
                    (self.town, self.weather, self.trouble, moved) = (Some(town), None, "", true);
                }
                Answer::Weather(w) => (self.weather, self.trouble, self.fetched) = (Some(w), "", Some(Instant::now())),
                Answer::Trouble(why) => self.trouble = why,
                // The link may have been changed meanwhile.
                Answer::Calendar(link, _) if link != self.calendar_link => {}
                Answer::Calendar(_, Ok(reading)) => {
                    self.agenda.events = reading.events;
                    self.agenda.known = true;
                    self.agenda.trouble = if reading.limited { PARTIAL_CALENDAR } else { "" };
                }
                Answer::Calendar(_, Err(why)) => self.agenda.trouble = why,
                Answer::Newest(None) => self.looked = "Could not ask GitHub. Try again later",
                Answer::Newest(Some(version)) => {
                    self.looked = "This is the newest version";
                    self.newer = Some(version).filter(|v| is_newer(v, VERSION));
                }
                Answer::Lyrics(key, found) => {
                    if key == self.lyrics_for {
                        self.lyrics = found.clone();
                    }
                    if self.known.len() > 60 {
                        self.known.clear();
                    }
                    if found != Lyrics::Offline {
                        self.known.insert(key, found);
                    }
                }
            }
        }
        moved
    }

    /// Looks up a typed town. Nothing typed turns the weather off.
    pub fn set_town(&mut self, name: &str) {
        (self.weather, self.trouble) = (None, "");
        if name.trim().is_empty() {
            self.town = None;
        } else if let Some(asks) = &self.weather_asks {
            self.asked = Some(Instant::now());
            let _ = asks.send(Ask::Find(name.trim().into()));
        }
    }

    /// Keeps the forecast fresh: every half hour, or after three minutes if the last try failed.
    pub fn keep_fresh(&mut self) {
        let (Some(town), Some(asks)) = (&self.town, &self.weather_asks) else { return };
        let wait = Duration::from_secs(if self.trouble.is_empty() { 1800 } else { 180 });
        if self.asked.is_none_or(|t| t.elapsed() > wait) {
            self.asked = Some(Instant::now());
            let _ = asks.send(Ask::Forecast(town.clone()));
        }
    }

    /// Uses another calendar, or none.
    pub fn set_calendar(&mut self, link: &str) {
        (self.calendar_link, self.calendar_asked) = (link.into(), None);
        self.agenda = Agenda::new(!link.is_empty());
    }

    /// Reads the calendar again every half hour, or after five minutes if the last try failed.
    pub fn keep_calendar(&mut self, now: Wall) {
        let Some(asks) = self.weather_asks.as_ref().filter(|_| self.agenda.on) else { return };
        let wait = Duration::from_secs(if matches!(self.agenda.trouble, "" | PARTIAL_CALENDAR) { 1800 } else { 300 });
        if self.calendar_asked.is_none_or(|t| t.elapsed() > wait) {
            self.calendar_asked = Some(Instant::now());
            let _ = asks.send(Ask::Calendar(self.calendar_link.clone(), now));
        }
    }

    /// Asks GitHub what the newest version is.
    pub fn look_for_newer(&mut self) {
        self.looked = "Asking GitHub...";
        if let Some(asks) = &self.weather_asks {
            let _ = asks.send(Ask::Newest);
        }
    }

    /// The weather, unless it is too old to trust.
    pub fn current(&self) -> Option<&Weather> {
        self.weather.as_ref().filter(|_| self.fetched.is_none_or(|t| t.elapsed() < Duration::from_secs(3 * 3600)))
    }

    /// Call while the lyrics page is open. Each song is looked up once.
    pub fn want_lyrics(&mut self, title: &str, artist: &str, length: f64) {
        let key = song_key(title, artist);
        if key == self.lyrics_for || !self.lyrics_on || title.is_empty() {
            return;
        }
        self.lyrics = match (self.known.get(&key), &self.lyric_asks) {
            (Some(l), _) => l.clone(),
            (None, Some(asks)) => {
                let _ = asks.send((title.into(), artist.into(), length));
                Lyrics::Looking
            }
            _ => Lyrics::Nothing,
        };
        self.lyrics_for = key;
    }

    /// Lets a failed lookup be tried again next time the page opens.
    pub fn retry_lyrics(&mut self) {
        if self.lyrics == Lyrics::Offline {
            self.lyrics_for.clear();
        }
    }

    pub fn degrees(&self, celsius: f64) -> String {
        let t = if self.fahrenheit { celsius * 1.8 + 32.0 } else { celsius };
        // Adding zero turns "-0" into "0".
        format!("{}°", t.round() + 0.0)
    }

    pub fn wind(&self, kmh: f64) -> String {
        if self.fahrenheit {
            format!("{:.0} mph", kmh / 1.609)
        } else {
            format!("{kmh:.0} km/h")
        }
    }
}

/// (picture, words) for a WMO weather code.
pub fn describe(code: u32, daylight: bool) -> (&'static str, &'static str) {
    match code {
        0 if daylight => ("☀️", "Clear sky"),
        0 => ("🌙", "Clear night"),
        1 if daylight => ("🌤️", "Mostly clear"),
        1 => ("🌙", "Mostly clear"),
        2 => ("⛅", "Partly cloudy"),
        3 => ("☁️", "Cloudy"),
        45 | 48 => ("☁️", "Fog"),
        51..=57 => ("🌦️", "Drizzle"),
        61..=67 => ("🌧️", "Rain"),
        71..=77 | 85 | 86 => ("🌨️", "Snow"),
        80..=82 => ("🌧️", "Showers"),
        95..=99 => ("⛈️", "Thunderstorm"),
        _ => ("☁️", ""),
    }
}

// ---------- fetching ----------

/// One encrypted request. Nothing is returned for "not found".
fn get(host: &str, path: &str) -> Result<Option<String>> {
    let url = Url { secure: true, host: host.into(), port: 443, path: String::new() };
    match web::send(w!("GET"), &url, path, "", None, 15, 3_000_000)? {
        (200, bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        (404, _) => Ok(None),
        _ => Err(E_FAIL.into()),
    }
}

fn newest() -> Result<Option<String>> {
    let Some(text) = get("api.github.com", "/repos/DarkAngelGR/synorama/releases/latest")? else { return Ok(None) };
    // Only ever shown if it looks like a version number.
    Ok(Some(string(&JsonObject::Parse(&HSTRING::from(text))?, "tag_name").trim_start_matches('v').to_string()).filter(|v| numbers(v).is_some()))
}

/// A calendar link in its parts, or what is wrong with it. "webcal" is another way to write "https".
pub fn calendar_link(typed: &str) -> std::result::Result<(Url, String), &'static str> {
    let typed = typed.trim();
    let text = match typed.split_once("://") {
        Some((kind, rest)) if kind.eq_ignore_ascii_case("webcal") || kind.eq_ignore_ascii_case("webcals") => format!("https://{rest}"),
        Some(_) => typed.to_string(),
        None => format!("https://{typed}"),
    };
    const ODD: &str = "That does not look like a link. It should start with https:// and usually ends with .ics";
    let start = text.find("://").ok_or(ODD)? + 3;
    let end = text[start..].find(['/', '?']).map_or(text.len(), |at| start + at);
    let path = text[end..].split('#').next().unwrap_or("");
    let url = Url::parse(&text[..end]).filter(|u| !u.exposed()).ok_or(ODD)?;
    if !path.starts_with('/') || path.len() > 2000 || !path.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(ODD);
    }
    Ok((url, path.to_string()))
}

fn events(link: &str, now: Wall) -> std::result::Result<Reading, &'static str> {
    let (url, path) = calendar_link(link)?;
    // Back to the start of this month, for the calendar widget.
    let (from, to) = (now - 32 * calendar::DAY, now + 62 * calendar::DAY);
    match web::send(w!("GET"), &url, &path, "", None, 25, 20_000_000) {
        Ok((200, bytes)) => calendar::read(&String::from_utf8_lossy(&bytes), from, to, now, calendar::here),
        Ok((300..=399, _)) => Err("That link leads somewhere else. Copy the .ics link itself"),
        Ok((401 | 403 | 404 | 410, _)) => Err("The calendar is not at that link any more"),
        _ => Err("Could not reach your calendar"),
    }
}

fn number(o: &JsonObject, name: &str) -> Result<f64> {
    o.GetNamedNumber(&HSTRING::from(name))
}

/// Missing and null both come back empty.
fn string(o: &JsonObject, name: &str) -> String {
    o.GetNamedString(&HSTRING::from(name)).map(|s| s.to_string()).unwrap_or_default()
}

fn objects(a: &JsonArray) -> Vec<JsonObject> {
    (0..a.Size().unwrap_or(0)).filter_map(|i| a.GetObjectAt(i).ok()).collect()
}

/// Understands "Paris" and "Paris, Texas".
fn find_town(typed: &str) -> Result<Option<Town>> {
    let (name, place) = typed.split_once(',').map_or((typed, String::new()), |(a, b)| (a, b.trim().to_lowercase()));
    let path = format!("/v1/search?count=20&language=en&name={}", encode(name.trim()));
    let Some(text) = get("geocoding-api.open-meteo.com", &path)? else { return Ok(None) };
    Ok(pick_town(&JsonObject::Parse(&HSTRING::from(text))?, &place))
}

fn pick_town(answer: &JsonObject, place: &str) -> Option<Town> {
    let found = objects(&answer.GetNamedArray(h!("results")).ok()?);
    let fits = |o: &&JsonObject| {
        place.is_empty() || ["admin1", "admin2", "country"].iter().any(|k| string(o, k).to_lowercase().contains(place)) || string(o, "country_code").to_lowercase() == place
    };
    let o = found.iter().find(fits)?;
    let area = if string(o, "country_code") == "US" { string(o, "admin1") } else { string(o, "country") };
    let name = string(o, "name");
    let name = if area.is_empty() { name } else { format!("{name}, {area}") };
    Some(Town {
        name: name.replace(|c: char| c.is_control() || c == '|', " "),
        latitude: number(o, "latitude").ok()?,
        longitude: number(o, "longitude").ok()?,
    })
}

fn forecast(town: &Town) -> Result<Weather> {
    // Two decimals is about a kilometre: plenty for the weather.
    let path = format!(
        "/v1/forecast?latitude={:.2}&longitude={:.2}&current=temperature_2m,apparent_temperature,weather_code,is_day,wind_speed_10m\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=6",
        town.latitude, town.longitude
    );
    let text = get("api.open-meteo.com", &path)?.ok_or_else(|| Error::from(E_FAIL))?;
    read_forecast(&text)
}

fn read_forecast(text: &str) -> Result<Weather> {
    let all = JsonObject::Parse(&HSTRING::from(text))?;
    let now = all.GetNamedObject(h!("current"))?;
    let daily = all.GetNamedObject(h!("daily"))?;
    let (dates, codes) = (daily.GetNamedArray(h!("time"))?, daily.GetNamedArray(h!("weather_code"))?);
    let (highs, lows) = (daily.GetNamedArray(h!("temperature_2m_max"))?, daily.GetNamedArray(h!("temperature_2m_min"))?);
    let mut days = Vec::new();
    for i in 0..dates.Size()? {
        days.push(Day {
            weekday: weekday(&dates.GetStringAt(i)?.to_string()),
            code: codes.GetNumberAt(i)? as u32,
            high: highs.GetNumberAt(i)?,
            low: lows.GetNumberAt(i)?,
        });
    }
    Ok(Weather {
        now: number(&now, "temperature_2m")?,
        feels: number(&now, "apparent_temperature")?,
        wind: number(&now, "wind_speed_10m")?,
        code: number(&now, "weather_code")? as u32,
        daylight: number(&now, "is_day")? != 0.0,
        rain: daily.GetNamedArray(h!("precipitation_probability_max")).and_then(|a| a.GetNumberAt(0)).unwrap_or(0.0),
        days,
    })
}

/// Day of the week of "2027-01-31", 0 = Sunday.
fn weekday(date: &str) -> usize {
    let mut parts = date.split('-').map(|p| p.parse::<usize>().unwrap_or(1));
    let (y, m, d) = (parts.next().unwrap_or(1).max(1), parts.next().unwrap_or(1).clamp(1, 12), parts.next().unwrap_or(1));
    let y = if m < 3 { y - 1 } else { y };
    (y + y / 4 - y / 100 + y / 400 + [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][m - 1] + d) % 7
}

// ---------- lyrics ----------

/// Drops the additions video sites put in titles, but keeps words like "remix" that change the song.
fn tidy(title: &str, artist: &str) -> (String, String) {
    const NOISE: [&str; 9] = ["official", "lyric", "video", "audio", "visuali", "feat", "ft.", " hd", "explicit"];
    let mut out = String::new();
    let mut rest = title;
    while let Some(start) = rest.find(['(', '[']) {
        let close = if rest[start..].starts_with('(') { ')' } else { ']' };
        let Some(end) = rest[start..].find(close).map(|e| start + e + 1) else { break };
        let inside = rest[start..end].to_lowercase();
        out += &rest[..start];
        if !NOISE.iter().any(|n| inside.contains(n)) {
            out += &rest[start..end];
        }
        rest = &rest[end..];
    }
    out += rest;
    let artist = artist.trim_end_matches(" - Topic").trim_end_matches("VEVO").trim().to_string();
    let title = out.split_whitespace().collect::<Vec<_>>().join(" ");
    // "Artist - Title" is how music videos are usually named.
    match title.split_once(" - ") {
        Some((a, t)) if artist.is_empty() || a.to_lowercase().contains(&artist.to_lowercase()) || artist.to_lowercase().replace(' ', "").contains(&a.to_lowercase().replace(' ', "")) => {
            (t.trim().to_string(), a.trim().to_string())
        }
        _ => (title, artist),
    }
}

fn find_lyrics(title: &str, artist: &str, length: f64) -> Result<Lyrics> {
    const HOST: &str = "lrclib.net";
    let (title, artist) = tidy(title, artist);
    let names = format!("track_name={}&artist_name={}", encode(&title), encode(&artist));
    if length > 0.0 {
        if let Some(text) = get(HOST, &format!("/api/get?{names}&duration={}", length.round()))? {
            let found = lyrics_from(&[JsonObject::Parse(&HSTRING::from(text))?], length);
            if matches!(found, Lyrics::Timed(_) | Lyrics::Instrumental) {
                return Ok(found);
            }
        }
    }
    let Some(text) = get(HOST, &format!("/api/search?{names}"))? else { return Ok(Lyrics::Missing) };
    Ok(lyrics_from(&objects(&JsonArray::Parse(&HSTRING::from(text))?), length))
}

/// Timed lyrics only when the length matches; otherwise they would drift, so plain ones are used.
fn lyrics_from(found: &[JsonObject], length: f64) -> Lyrics {
    let off = |o: &JsonObject| (number(o, "duration").unwrap_or(0.0) - length).abs();
    let mut close: Vec<&JsonObject> = found.iter().filter(|o| off(o) <= 3.0).collect();
    close.sort_by(|a, b| off(a).total_cmp(&off(b)));
    for o in &close {
        let lines = read_lrc(&string(o, "syncedLyrics"));
        if !lines.is_empty() {
            return Lyrics::Timed(lines);
        }
    }
    if close.iter().any(|o| o.GetNamedBoolean(h!("instrumental")).unwrap_or(false)) {
        return Lyrics::Instrumental;
    }
    for o in close.into_iter().chain(found) {
        let plain = string(o, "plainLyrics");
        if !plain.trim().is_empty() {
            return Lyrics::Plain(plain.lines().map(|l| l.trim().to_string()).collect());
        }
    }
    Lyrics::Missing
}

/// Reads "[01:02.50] words" lines. A line may carry several times.
fn read_lrc(text: &str) -> Vec<(f64, String)> {
    const MAX_LINES: usize = 4_000;
    const MAX_STAMPS: usize = 64;
    let mut lines = Vec::new();
    for line in text.lines().filter(|l| l.len() <= 4096) {
        let (mut rest, mut times) = (line.trim(), Vec::new());
        while let Some((stamp, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let time = stamp.split_once(':').and_then(|(m, s)| Some(m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?));
            let Some(time) = time else { break };
            if times.len() == MAX_STAMPS {
                times.clear();
                break;
            }
            times.push(time);
            rest = after.trim_start();
        }
        let words = if rest.is_empty() { "♪" } else { rest };
        if words.len() <= 1024 {
            lines.extend(times.into_iter().take(MAX_LINES - lines.len()).map(|t| (t, words.to_string())));
        }
        if lines.len() == MAX_LINES {
            break;
        }
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines
}

/// The line being sung, if the first one has started.
pub fn line_at(lines: &[(f64, String)], at: f64) -> Option<usize> {
    lines.iter().rposition(|(t, _)| *t <= at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_lines_are_read_in_order() {
        let l = read_lrc("[ar:Someone]\n[00:10.50] first\n[01:00.00][00:20.00] again\n[00:30.00]\nno time");
        assert_eq!(l, vec![(10.5, "first".into()), (20.0, "again".into()), (30.0, "♪".into()), (60.0, "again".into())]);
        assert_eq!(line_at(&l, 5.0), None);
        assert_eq!(line_at(&l, 20.0), Some(1));
        assert_eq!(line_at(&l, 500.0), Some(3));
    }

    #[test]
    fn repeated_lyric_timestamps_have_limits() {
        let many = format!("{}{}\n[0:1]ok", "[0:0]".repeat(1000), "x".repeat(5000));
        assert_eq!(read_lrc(&many), [(1.0, "ok".into())]);
        assert!(read_lrc(&"[0:0]".repeat(65)).is_empty());
        assert!(read_lrc(&format!("[0:0]{}", "x".repeat(1025))).is_empty());
        assert_eq!(read_lrc(&"[0:0]a\n".repeat(5000)).len(), 4000);
    }

    #[test]
    fn titles_are_tidied() {
        let t = |a: &str, b: &str| tidy(a, b);
        assert_eq!(t("Some Band - A Song (Official Video) [HD]", "Some Band"), ("A Song [HD]".into(), "Some Band".into()));
        assert_eq!(t("A Song (feat. Other)", "Some Band - Topic"), ("A Song".into(), "Some Band".into()));
        assert_eq!(t("A Song (Techno Sped Up)", "X"), ("A Song (Techno Sped Up)".into(), "X".into()));
        assert_eq!(t("Some Band - A Song", "SomeBandVEVO"), ("A Song".into(), "Some Band".into()));
        assert_eq!(t("Odd (title", "X"), ("Odd (title".into(), "X".into()));
    }

    #[test]
    fn a_different_length_never_gives_timed_lyrics() {
        let song = |d: f64| JsonObject::Parse(&HSTRING::from(format!(r#"{{"duration":{d},"instrumental":false,"plainLyrics":"la\nla","syncedLyrics":"[00:01.00] la"}}"#))).unwrap();
        assert!(matches!(lyrics_from(&[song(200.0)], 201.0), Lyrics::Timed(_)));
        assert!(matches!(lyrics_from(&[song(200.0)], 150.0), Lyrics::Plain(_)));
        assert_eq!(lyrics_from(&[], 150.0), Lyrics::Missing);
        let empty = JsonObject::Parse(h!(r#"{"duration":150,"instrumental":true,"plainLyrics":null,"syncedLyrics":null}"#)).unwrap();
        assert_eq!(lyrics_from(&[empty], 150.0), Lyrics::Instrumental);
    }

    #[test]
    fn towns_can_be_narrowed_down() {
        let all = JsonObject::Parse(h!(r#"{"results":[{"name":"Paris","latitude":48.85,"longitude":2.35,"country":"France","country_code":"FR","admin1":"Ile"},{"name":"Paris","latitude":33.66,"longitude":-95.5,"country":"United States","country_code":"US","admin1":"Texas"}]}"#)).unwrap();
        assert_eq!(pick_town(&all, "").unwrap().name, "Paris, France");
        assert_eq!(pick_town(&all, "texas").unwrap().name, "Paris, Texas");
        assert_eq!(pick_town(&all, "us").unwrap().name, "Paris, Texas");
        assert!(pick_town(&all, "mars").is_none());
        let odd = JsonObject::Parse(h!(r#"{"results":[{"name":"a\nb","country":"c|d","latitude":1,"longitude":2}]}"#)).unwrap();
        assert_eq!(pick_town(&odd, "").unwrap().name, "a b, c d");
    }

    #[test]
    fn weekdays_and_units() {
        assert_eq!(weekday("2027-01-01"), 5);
        assert_eq!(weekday("2028-02-29"), 2);
        let mut o = Online::default();
        assert_eq!(o.degrees(-0.3), "0°");
        o.fahrenheit = true;
        assert_eq!(o.degrees(10.0), "50°");
    }

    #[test]
    fn calendar_links_are_checked() {
        let t = |s: &str| calendar_link(s).map(|(u, p)| format!("{}{p}", u.text()));
        assert_eq!(t(" webcal://p1-caldav.icloud.com/published/2/abc ").unwrap(), "https://p1-caldav.icloud.com/published/2/abc");
        assert_eq!(t("https://calendar.google.com/calendar/ical/me%40example.com/private-1a/basic.ics").unwrap(), "https://calendar.google.com/calendar/ical/me%40example.com/private-1a/basic.ics");
        assert_eq!(t("example.com/c.ics?key=a+b,c&x=1#top").unwrap(), "https://example.com/c.ics?key=a+b,c&x=1");
        assert_eq!(t("http://nas/cal.ics").unwrap(), "http://nas/cal.ics");
        assert!(t("http://[2001:db8::1]/cal.ics").is_err());
        assert!(t("http://[fd00::1]/cal.ics").is_ok());
        for bad in ["", "hello", "http://example.com/a.ics", "file:///c:/a.ics", "https://a.com/b c.ics", "https://me@a.com/b.ics", "https://a.com/\r\nX: y", "https://"] {
            assert!(t(bad).is_err(), "{bad}");
        }
    }

    /// Talks to the real services, about a well known place and song.
    #[test]
    #[ignore]
    fn live_services_answer() {
        let town = find_town("Paris, Texas").unwrap().unwrap();
        assert_eq!(town.name, "Paris, Texas");
        let w = forecast(&town).unwrap();
        assert_eq!(w.days.len(), 6);
        println!("{w:?}");
        assert!(find_town("qqzzxxy").unwrap().is_none());
        let Lyrics::Timed(lines) = find_lyrics("Queen - Bohemian Rhapsody (Official Video)", "Queen", 354.0).unwrap() else { panic!("no timed lyrics") };
        println!("{} timed lines", lines.len());
        assert_eq!(find_lyrics("qqzzxxy no such song", "nobody qqzz", 100.0).unwrap(), Lyrics::Missing);
        println!("newest version: {:?}", newest().unwrap());
        // Google's public list of holidays.
        let holidays = events("https://calendar.google.com/calendar/ical/en.usa%23holiday%40group.v.calendar.google.com/public/basic.ics", 20_819 * calendar::DAY).unwrap().events;
        println!("{} holidays, first {:?}", holidays.len(), holidays.first());
        assert!(!holidays.is_empty());
    }
}
