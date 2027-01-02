//! Events from the user's calendar, read from the text of an iCalendar (.ics) link.
//! Fetching it is up to online.rs; nothing here touches the network.
use std::collections::{HashMap, HashSet};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// Seconds since 1970 on the clock on the wall, wherever that wall is.
pub type Wall = i64;
pub const DAY: i64 = 86_400;
/// How long before an event the island says so.
const NOTICE: i64 = 600;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Event {
    pub start: Wall,
    /// Not included.
    pub end: Wall,
    pub all_day: bool,
    pub title: String,
}

// ---------- limits ----------

const TOO_BIG: &str = "That calendar is too big to read";
const EVENT_WORK: i64 = 2_000_000;
const MAX_DATES: usize = EVENT_WORK as usize / 40;

thread_local! {
    /// Work left for this file, so that no file, however odd, can keep Synorama busy for long.
    static LEFT: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// Takes some of what is left. False once it has run out.
fn spend(work: usize) -> bool {
    LEFT.with(|l| {
        l.set(l.get().saturating_sub(work as i64));
        l.get() > 0
    })
}

/// Count work against both limits. A failed event still costs the file its share.
fn event_budget<T>(work: impl FnOnce() -> T) -> Option<T> {
    let before = LEFT.get();
    let allowed = before.min(EVENT_WORK);
    LEFT.set(allowed);
    let result = work();
    let left = LEFT.get().max(0);
    LEFT.set(before - allowed + left);
    (left > 0).then_some(result)
}

// ---------- dates ----------

/// Days since 1970 of a date. Months outside 1 to 12 carry over into other years.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let (y, m) = (y + (m - 1).div_euclid(12), (m - 1).rem_euclid(12) + 1);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Year, month and day.
pub fn date(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z - era * 146_097;
    let y = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * y + y / 4 - y / 100);
    let m = (5 * of_year + 2) / 153;
    let (d, m) = (of_year - (153 * m + 2) / 5 + 1, if m < 10 { m + 3 } else { m - 9 });
    (y + era * 400 + i64::from(m <= 2), m, d)
}

/// 0 = Sunday
pub fn weekday(day: i64) -> i64 {
    (day + 4).rem_euclid(7)
}

fn month_length(y: i64, m: i64) -> i64 {
    days(y, m + 1, 1) - days(y, m, 1)
}

pub fn wall(t: &SYSTEMTIME) -> Wall {
    days(t.wYear as i64, t.wMonth as i64, t.wDay as i64) * DAY + t.wHour as i64 * 3600 + t.wMinute as i64 * 60 + t.wSecond as i64
}

/// Turns universal time into the time on this PC's clock.
pub fn here(utc: i64) -> Wall {
    let ticks = ((utc + 11_644_473_600).max(0) as u64) * 10_000_000;
    let (mut a, mut b) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        if FileTimeToSystemTime(&file, &mut a).is_err() || SystemTimeToTzSpecificLocalTime(None, &a, &mut b).is_err() {
            return utc;
        }
    }
    wall(&b)
}

// ---------- repeating ----------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Clone, Debug)]
struct Rule {
    every: Every,
    interval: i64,
    count: Option<usize>,
    /// As written; a "Z" at the end means universal time.
    until: Option<Time>,
    /// Which one (2nd, or -1 for the last; 0 for each) and the day of the week.
    weekdays: Vec<(i64, i64)>,
    month_days: Vec<i64>,
    months: Vec<i64>,
    positions: Vec<i64>,
    week_start: i64,
}

fn day_name(s: &str) -> Option<i64> {
    ["SU", "MO", "TU", "WE", "TH", "FR", "SA"].iter().position(|d| *d == s).map(|i| i as i64)
}

impl Rule {
    fn read(text: &str) -> Option<Rule> {
        let mut r = Rule { every: Every::Day, interval: 1, count: None, until: None, weekdays: vec![], month_days: vec![], months: vec![], positions: vec![], week_start: 1 };
        let numbers = |v: &str| v.split(',').filter_map(|n| n.trim().parse().ok()).take(62).collect::<Vec<i64>>();
        let mut known = false;
        for (name, v) in text.split(';').filter_map(|p| p.split_once('=')) {
            match name.to_ascii_uppercase().as_str() {
                "FREQ" => {
                    r.every = match v.to_ascii_uppercase().as_str() {
                        "DAILY" => Every::Day,
                        "WEEKLY" => Every::Week,
                        "MONTHLY" => Every::Month,
                        "YEARLY" => Every::Year,
                        _ => return None,
                    };
                    known = true;
                }
                "INTERVAL" => r.interval = v.parse().ok().filter(|n| (1..=10_000).contains(n)).unwrap_or(1),
                "COUNT" => r.count = v.parse().ok(),
                "UNTIL" => r.until = Time::read(v, None),
                "BYDAY" => {
                    r.weekdays = v
                        .split(',')
                        .filter_map(|d| {
                            let d = d.trim();
                            let at = d.len().checked_sub(2).filter(|at| d.is_char_boundary(*at))?;
                            Some((d[..at].trim_start_matches('+').parse().unwrap_or(0), day_name(&d[at..])?))
                        })
                        .take(100)
                        .collect()
                }
                "BYMONTHDAY" => r.month_days = numbers(v),
                "BYMONTH" => r.months = numbers(v),
                "BYSETPOS" => r.positions = numbers(v),
                "WKST" => r.week_start = day_name(v).unwrap_or(1),
                _ => {}
            }
        }
        for list in [&mut r.month_days, &mut r.months, &mut r.positions] {
            list.sort_unstable();
            list.dedup();
        }
        r.weekdays.sort_unstable();
        r.weekdays.dedup();
        known.then_some(r)
    }

    /// The days of one month this rule picks.
    fn in_month(&self, y: i64, m: i64, usual: i64) -> Vec<i64> {
        let (first, length) = (days(y, m, 1), month_length(y, m));
        let by_number = |list: &[i64]| -> Vec<i64> { list.iter().map(|&d| if d < 0 { length + d + 1 } else { d }).filter(|d| (1..=length).contains(d)).map(|d| first + d - 1).collect() };
        let mut out = match (self.weekdays.is_empty(), self.month_days.is_empty()) {
            (true, true) => by_number(&[usual]),
            (true, false) => by_number(&self.month_days),
            (false, plain) => {
                let allowed = by_number(&self.month_days);
                let mut picked = Vec::new();
                for &(which, name) in &self.weekdays {
                    let all: Vec<i64> = (first..first + length).filter(|d| weekday(*d) == name).collect();
                    match which {
                        0 => picked.extend(all),
                        n if n > 0 => picked.extend(all.get(n as usize - 1)),
                        n => picked.extend(all.len().checked_sub(n.unsigned_abs() as usize).map(|i| all[i])),
                    }
                }
                picked.retain(|d| plain || allowed.contains(d));
                picked
            }
        };
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Every start between two moments. All are on the same wall as `start`.
    fn starts(&self, start: Wall, until: Option<Wall>, from: Wall, to: Wall) -> Vec<Wall> {
        let (day, time) = (start.div_euclid(DAY), start.rem_euclid(DAY));
        let (y, m, d) = date(day);
        let week = day - (weekday(day) - self.week_start).rem_euclid(7);
        let last = until.map_or(to, |u| u.min(to));
        // Counting has to begin at the beginning; otherwise skip to just before what is wanted.
        let ahead = if self.count.is_some() { 0 } else { (from.div_euclid(DAY) - day).max(0) };
        let length = match self.every {
            Every::Day => 1,
            Every::Week => 7,
            Every::Month => 31,
            Every::Year => 366,
        };
        let skip = (ahead / (length * self.interval) - 1).max(0);
        let (mut out, mut seen) = (Vec::new(), 0);
        let work = (1 + self.weekdays.len() + self.month_days.len() + self.positions.len()) * self.months.len().max(1);
        for k in skip..skip + 20_000 {
            if !spend(work) {
                break;
            }
            let step = k * self.interval;
            let (begins, mut found) = match self.every {
                Every::Day => (day + step, vec![day + step]),
                Every::Week => {
                    let monday = week + 7 * step;
                    let names: Vec<i64> = if self.weekdays.is_empty() { vec![weekday(day)] } else { self.weekdays.iter().map(|w| w.1).collect() };
                    (monday, (monday..monday + 7).filter(|d| names.contains(&weekday(*d))).collect())
                }
                Every::Month => (days(y, m + step, 1), {
                    let (y, m, _) = date(days(y, m + step, 1));
                    self.in_month(y, m, d)
                }),
                Every::Year => (days(y + step, 1, 1), {
                    let own = [m];
                    let months = if self.months.is_empty() { &own[..] } else { &self.months[..] };
                    let mut all: Vec<i64> = months.iter().filter(|m| (1..=12).contains(*m)).flat_map(|&m| self.in_month(y + step, m, d)).collect();
                    all.sort_unstable();
                    all
                }),
            };
            if begins * DAY > last {
                break;
            }
            if self.every != Every::Year && !self.months.is_empty() {
                found.retain(|d| self.months.contains(&date(*d).1));
            }
            if self.every == Every::Day {
                found.retain(|d| self.weekdays.is_empty() || self.weekdays.iter().any(|w| w.1 == weekday(*d)));
                found.retain(|d| self.month_days.is_empty() || self.month_days.iter().any(|n| *n == date(*d).2));
            }
            if !self.positions.is_empty() {
                let n = found.len() as i64;
                let keep: Vec<i64> = self.positions.iter().map(|p| if *p < 0 { n + p } else { p - 1 }).collect();
                found = found.iter().enumerate().filter(|(i, _)| keep.contains(&(*i as i64))).map(|(_, d)| *d).collect();
            }
            for at in found.into_iter().map(|d| d * DAY + time).filter(|at| *at >= start) {
                seen += 1;
                if at > last || self.count.is_some_and(|n| seen > n) {
                    return out;
                }
                if at >= from {
                    out.push(at);
                }
            }
        }
        out
    }
}

// ---------- times and zones ----------

#[derive(Clone, PartialEq, Debug)]
struct Time {
    at: Wall,
    whole_day: bool,
    utc: bool,
    zone: Option<String>,
}

impl Time {
    /// "20270131", "20270131T090000" or "20270131T090000Z".
    fn read(text: &str, zone: Option<&str>) -> Option<Time> {
        let text = text.trim();
        let n = |a: usize, b: usize| text.get(a..b)?.parse::<i64>().ok();
        let (y, m, d) = (n(0, 4)?, n(4, 6)?, n(6, 8)?);
        if !(1900..=2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        let day = days(y, m, d) * DAY;
        if text.len() == 8 {
            return Some(Time { at: day, whole_day: true, utc: false, zone: None });
        }
        let at = day + n(9, 11)? * 3600 + n(11, 13)? * 60 + n(13, 15).unwrap_or(0);
        Some(Time { at, whole_day: false, utc: text.ends_with('Z'), zone: zone.map(str::to_string) })
    }
}

/// One half of a time zone: summer or winter time.
struct Season {
    start: Wall,
    before: i64,
    offset: i64,
    rule: Option<Rule>,
    dates: Vec<Wall>,
}

impl Season {
    /// The last time this season began, up to `at`.
    fn began(&self, at: Wall) -> Option<Wall> {
        let ruled = self.rule.as_ref().and_then(|r| {
            let until = r.until.as_ref().map(|u| if u.utc { u.at + self.before } else { u.at });
            r.starts(self.start, until, at - 800 * DAY, at).last().copied()
        });
        // A rule can have ended long ago.
        let ended = self.rule.as_ref().and_then(|r| r.until.as_ref()).filter(|u| ruled.is_none() && u.at <= at).map(|u| u.at);
        self.dates.iter().copied().chain([self.start]).chain(ruled).chain(ended).filter(|t| *t <= at).max()
    }
}

#[derive(Default)]
struct Zone {
    id: String,
    seasons: Vec<Season>,
}

impl Zone {
    /// Seconds ahead of universal time.
    fn offset(&self, at: Wall) -> i64 {
        if !spend(self.seasons.len()) || !spend(self.seasons.iter().map(|s| s.dates.len() / 4).sum()) {
            return 0;
        }
        let current = self.seasons.iter().take_while(|_| spend(0)).filter_map(|s| Some((s.began(at)?, s.offset))).max_by_key(|s| s.0);
        current.map(|s| s.1).or_else(|| self.seasons.iter().min_by_key(|s| s.start).map(|s| s.before)).unwrap_or(0)
    }
}

/// "+0130" in seconds.
fn offset(text: &str) -> i64 {
    let (sign, digits) = text.trim().strip_prefix('-').map_or((1, text.trim().trim_start_matches('+')), |d| (-1, d));
    let n = |a: usize| digits.get(a..a + 2).and_then(|d| d.parse::<i64>().ok()).unwrap_or(0);
    sign * (n(0) * 3600 + n(2) * 60 + n(4))
}

/// "P1DT2H30M" in seconds.
fn length(text: &str) -> i64 {
    let (mut total, mut number) = (0, 0);
    for c in text.chars() {
        match c {
            '0'..='9' => number = (number * 10 + c as i64 - '0' as i64).min(1_000_000),
            _ => {
                total += number * match c { 'W' => 7 * DAY, 'D' => DAY, 'H' => 3600, 'M' => 60, 'S' => 1, _ => 0 };
                number = 0;
            }
        }
    }
    total
}

// ---------- the file ----------

/// A line in its parts: name, zone, value.
fn split(line: &str) -> Option<(String, Option<&str>, &str)> {
    let mut quoted = false;
    let colon = line.char_indices().find(|(_, c)| {
        quoted ^= *c == '"';
        *c == ':' && !quoted
    })?.0;
    let mut parts = line[..colon].split(';');
    let name = parts.next()?.to_ascii_uppercase();
    let zone = parts.find_map(|p| p.split_once('=').filter(|(k, _)| k.eq_ignore_ascii_case("TZID"))).map(|(_, v)| v.trim_matches('"')).filter(|v| v.len() <= 200);
    Some((name, zone, &line[colon + 1..]))
}

fn words(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text.chars());
    while let Some(c) = rest.next() {
        out.push(match c {
            '\\' => match rest.next() {
                Some('n' | 'N') | None => ' ',
                Some(c) => c,
            },
            c if c.is_control() => ' ',
            c => c,
        });
    }
    out.trim().chars().take(200).collect()
}

#[derive(Default)]
struct Entry {
    id: usize,
    title: String,
    start: Option<Time>,
    end: Option<Time>,
    length: Option<i64>,
    rule: Option<Rule>,
    extra: Vec<Time>,
    without: Vec<Time>,
    /// This entry replaces one repeat of another.
    replaces: Option<Time>,
    cancelled: bool,
    too_many_dates: bool,
}

pub struct Reading {
    pub events: Vec<Event>,
    pub limited: bool,
}

/// The events between two moments on this PC's clock, in order, or what is wrong with the file.
/// `local` turns universal time into the time here.
pub fn read(text: &str, from: Wall, to: Wall, now: Wall, local: impl Fn(i64) -> Wall) -> Result<Reading, &'static str> {
    if !text.trim_start_matches('\u{feff}').trim_start().get(..15).is_some_and(|t| t.eq_ignore_ascii_case("BEGIN:VCALENDAR")) {
        return Err("That link is not a calendar. Look for one that ends with .ics");
    }
    LEFT.set(50_000_000);
    // Long lines are cut in pieces; the rest starts with a space.
    let mut lines: Vec<String> = Vec::new();
    for line in text.split('\n').map(|l| l.trim_end_matches('\r')) {
        match (line.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(more), Some(last)) => last.push_str(more),
            _ if !spend(20) => return Err(TOO_BIG),
            _ => lines.push(line.to_string()),
        }
    }
    let (mut zones, mut entries): (Vec<Zone>, Vec<Entry>) = Default::default();
    let mut ids = HashMap::new();
    let mut inside: Vec<String> = Vec::new();
    for (name, zone, value) in lines.iter().filter_map(|l| split(l)) {
        match name.as_str() {
            "BEGIN" => {
                let what = value.trim().to_ascii_uppercase();
                match what.as_str() {
                    "VEVENT" if !spend(200) => return Err(TOO_BIG),
                    "VEVENT" => entries.push(Entry::default()),
                    "VTIMEZONE" => zones.push(Zone::default()),
                    "STANDARD" | "DAYLIGHT" => {
                        if let Some(z) = zones.last_mut() {
                            if !spend(200) {
                                return Err(TOO_BIG);
                            }
                            z.seasons.push(Season { start: 0, before: 0, offset: 0, rule: None, dates: vec![] });
                        }
                    }
                    _ => {}
                }
                inside.push(what);
                continue;
            }
            "END" => {
                inside.pop();
                continue;
            }
            _ => {}
        }
        let times = || value.split(',').filter_map(|v| Time::read(v.split('/').next()?, zone)).take_while(|_| spend(40));
        match inside.last().map(String::as_str) {
            Some("VTIMEZONE") if name == "TZID" => {
                if let Some(z) = zones.last_mut() {
                    z.id = value.trim().to_string();
                }
            }
            Some("STANDARD" | "DAYLIGHT") => {
                let Some(s) = zones.last_mut().and_then(|z| z.seasons.last_mut()) else { continue };
                match name.as_str() {
                    "DTSTART" => s.start = times().next().map_or(0, |t| t.at),
                    "TZOFFSETFROM" => s.before = offset(value),
                    "TZOFFSETTO" => s.offset = offset(value),
                    "RRULE" => s.rule = Rule::read(value),
                    "RDATE" => s.dates.extend(times().map(|t| t.at)),
                    _ => {}
                }
            }
            Some("VEVENT") => {
                let Some(e) = entries.last_mut() else { continue };
                match name.as_str() {
                    "UID" => {
                        // Hash even a long UID just once here, never once per occurrence.
                        let next = ids.len() + 1;
                        e.id = *ids.entry(value.trim()).or_insert(next);
                    }
                    "SUMMARY" => e.title = words(value),
                    "DTSTART" => e.start = times().next(),
                    "DTEND" => e.end = times().next(),
                    "DURATION" => e.length = Some(length(value)),
                    "RRULE" => e.rule = Rule::read(value),
                    "RDATE" | "EXDATE" if !e.too_many_dates => {
                        let left = MAX_DATES - e.extra.len() - e.without.len();
                        let dates = if name == "RDATE" { &mut e.extra } else { &mut e.without };
                        dates.extend(times().take(left + 1));
                        e.too_many_dates = e.extra.len() + e.without.len() > MAX_DATES;
                    }
                    "RECURRENCE-ID" => e.replaces = times().next(),
                    "STATUS" => e.cancelled = value.trim().eq_ignore_ascii_case("CANCELLED"),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    drop(ids);
    drop(lines);
    if !spend(0) {
        return Err(TOO_BIG);
    }
    let zone_of = |t: &Time| t.zone.as_ref().filter(|_| !t.utc && spend(1 + zones.len() / 4)).and_then(|id| zones.iter().find(|z| z.id == *id));
    // Times with a zone become universal. Those without one mean the same hour everywhere.
    let fixed = |t: &Time| t.utc || zone_of(t).is_some();
    let universal = |t: &Time| t.at - zone_of(t).map_or(0, |z| z.offset(t.at));
    let mut limited = false;
    let mut replaced = HashSet::new();
    for e in &entries {
        if let Some(t) = &e.replaces {
            if let Some(moment) = event_budget(|| universal(t)) {
                replaced.insert((e.id, moment));
            } else {
                limited = true;
            }
        }
    }
    let mut out = Vec::new();
    let expand = |out: &mut Vec<_>, index: usize, e: &Entry, start: &Time| {
        let usual = if start.whole_day { DAY } else { 0 };
        let lasts = match (&e.end, e.length) {
            (Some(end), _) => universal(end) - universal(start),
            (None, Some(l)) => l,
            _ => usual,
        };
        let lasts = lasts.clamp(usual, 400 * DAY);
        let starts = match &e.rule {
            Some(rule) => {
                let until = rule.until.as_ref().map(|u| match (u.whole_day, u.utc) {
                    (true, _) => u.at + DAY - 1,
                    (_, true) => u.at + zone_of(start).map_or(0, |z| z.offset(u.at)),
                    _ => u.at,
                });
                // A day to spare on both sides, for the difference between zones.
                rule.starts(start.at, until, from - lasts - DAY, to + DAY)
            }
            None => vec![start.at],
        };
        let without: HashSet<i64> = e.without.iter().take_while(|_| spend(1)).map(universal).collect();
        for at in starts.into_iter().chain(e.extra.iter().map(|t| t.at)) {
            if !spend(1) {
                break;
            }
            let this = Time { at, ..start.clone() };
            let moment = universal(&this);
            if without.contains(&moment) || (e.replaces.is_none() && replaced.contains(&(e.id, moment))) {
                continue;
            }
            let (begins, ends) = if fixed(&this) { (local(moment), local(moment + lasts)) } else { (at, at + lasts) };
            if ends.max(begins + 1) > from && begins < to {
                spend(100);
                let title = if e.title.is_empty() { "Busy".into() } else { e.title.clone() };
                out.push((index, Event { start: begins, end: ends, all_day: start.whole_day, title }));
            }
        }
    };
    for (index, e) in entries.iter().enumerate().filter(|(_, e)| !e.cancelled) {
        let Some(start) = &e.start else { continue };
        if !spend(0) {
            return Err(TOO_BIG);
        }
        let before = out.len();
        if e.too_many_dates || event_budget(|| expand(&mut out, index, e, start)).is_none() {
            out.truncate(before);
            limited = true;
        }
    }
    if !spend(0) {
        return Err(TOO_BIG);
    }
    let order = |(_, a): &(usize, Event), (_, b): &(usize, Event)| (a.start, !a.all_day, &a.title, a.end).cmp(&(b.start, !b.all_day, &b.title, b.end));
    out.sort_by(order);
    out.dedup_by(|a, b| a.1 == b.1);
    if out.len() > 1000 {
        limited = true;
        // Keep ongoing and upcoming events first, then the most recent past. One
        // repeating entry cannot use all the places when the calendar is crowded.
        out.sort_by_key(|(_, e)| {
            let over = e.end.max(e.start + 1) <= now;
            (over, if over { -e.end } else { e.start })
        });
        let mut counts = vec![0; entries.len()];
        out.retain(|(index, _)| {
            counts[*index] += 1;
            counts[*index] <= 500
        });
        out.truncate(1000);
        out.sort_by(order);
    }
    Ok(Reading { events: out.into_iter().map(|(_, e)| e).collect(), limited })
}

// ---------- what is shown ----------

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub fn hour(at: Wall) -> String {
    let s = at.rem_euclid(DAY);
    format!("{:02}:{:02}", s / 3600, s / 60 % 60)
}

impl Event {
    /// "Today", "Tomorrow" or "Mon 4 Jan".
    pub fn day(&self, now: Wall) -> String {
        // Something that began earlier and is still going on belongs to today.
        let day = self.start.max(now.min(self.end - 1)).div_euclid(DAY);
        match day - now.div_euclid(DAY) {
            0 => "Today".into(),
            1 => "Tomorrow".into(),
            _ => {
                let (_, m, d) = date(day);
                format!("{} {d} {}", DAYS[weekday(day) as usize], MONTHS[m as usize - 1])
            }
        }
    }

    pub fn hours(&self) -> String {
        if self.all_day {
            "All day".into()
        } else if self.end - self.start >= DAY || self.end == self.start {
            hour(self.start)
        } else {
            format!("{} - {}", hour(self.start), hour(self.end))
        }
    }

    /// In one short word or two: "Now", "18:30" or "Tomorrow 10:00".
    pub fn when(&self, now: Wall) -> String {
        if self.all_day {
            self.day(now)
        } else if self.now(now) {
            "Now".into()
        } else if self.start.div_euclid(DAY) > now.div_euclid(DAY) {
            format!("{} {}", self.day(now), hour(self.start))
        } else {
            hour(self.start)
        }
    }

    pub fn now(&self, now: Wall) -> bool {
        !self.all_day && self.start <= now && now < self.end
    }
}

#[derive(Default)]
pub struct Agenda {
    /// There is a link.
    pub on: bool,
    /// The events have arrived at least once.
    pub known: bool,
    pub events: Vec<Event>,
    pub trouble: &'static str,
    /// The time, kept up to date by whoever draws.
    pub now: Wall,
    told: Vec<(Wall, String)>,
}

impl Agenda {
    pub fn new(on: bool) -> Agenda {
        Agenda { on, ..Default::default() }
    }

    /// Everything that is not over yet.
    pub fn coming(&self, now: Wall) -> Vec<&Event> {
        self.events.iter().filter(|e| e.end.max(e.start + 1) > now).collect()
    }

    /// What to be ready for: the next thing with a time, or else something about today.
    pub fn next(&self, now: Wall) -> Option<&Event> {
        let soon = |e: &&&Event| !e.all_day && e.start + 900 > now && e.start < now + 2 * DAY;
        let coming = self.coming(now);
        coming.iter().find(soon).or_else(|| coming.iter().find(|e| e.all_day && e.start <= now)).copied()
    }

    /// Is there anything on this day (counted from 1970)?
    pub fn busy(&self, day: i64) -> bool {
        self.events.iter().any(|e| e.start < (day + 1) * DAY && e.end.max(e.start + 1) > day * DAY)
    }

    /// A message shortly before an event, once.
    pub fn due(&mut self, now: Wall) -> Option<String> {
        self.told.retain(|t| t.0 > now - DAY);
        let told = &self.told;
        let e = self.events.iter().find(|e| !e.all_day && (1..=NOTICE).contains(&(e.start - now)) && !told.iter().any(|t| t.0 == e.start && t.1 == e.title))?;
        let text = format!("{} in {} min", e.title.chars().take(36).collect::<String>().trim_end(), (e.start - now + 59) / 60);
        let key = (e.start, e.title.clone());
        self.told.push(key);
        Some(text)
    }

    /// Made up, for pictures and tests.
    pub fn sample(now: Wall) -> Agenda {
        let day = now.div_euclid(DAY) * DAY;
        let e = |days: i64, from: i64, to: i64, title: &str| Event { start: day + days * DAY + from * 60, end: day + days * DAY + to * 60, all_day: (from, to) == (0, 1440), title: title.into() };
        let events = vec![e(0, 1260, 1320, "Film night"), e(1, 600, 660, "Coffee with Sam"), e(3, 0, 1440, "Grandma's birthday"), e(4, 1110, 1200, "Guitar lesson"), e(6, 570, 600, "Dentist"), e(11, 1140, 1260, "Book club"), e(18, 1110, 1200, "Guitar lesson")];
        Agenda { on: true, known: true, events, now, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Wall {
        Time::read(text, None).unwrap().at
    }

    fn file(body: &str) -> String {
        const ZONES: &str = "BEGIN:VTIMEZONE\nTZID:America/New_York\nBEGIN:DAYLIGHT\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0400\nDTSTART:19700308T020000\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\nEND:DAYLIGHT\nBEGIN:STANDARD\nTZOFFSETFROM:-0400\nTZOFFSETTO:-0500\nDTSTART:19701101T020000\nRRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\nEND:STANDARD\nEND:VTIMEZONE\n";
        format!("BEGIN:VCALENDAR\n{ZONES}{body}\nEND:VCALENDAR\n").replace('\n', "\r\n")
    }

    /// Starts, as read on a clock showing universal time.
    fn starts(body: &str, from: &str, to: &str) -> Vec<String> {
        let show = |t: Wall| {
            let (y, m, d) = date(t.div_euclid(DAY));
            format!("{y}-{m:02}-{d:02} {}", hour(t))
        };
        read(&file(body), at(from), at(to), at(from), |t| t).unwrap().events.iter().map(|e| show(e.start)).collect()
    }

    fn rule(start: &str, rule: &str, from: &str, to: &str) -> Vec<String> {
        starts(&format!("BEGIN:VEVENT\nUID:a\nDTSTART:{start}\nRRULE:{rule}\nSUMMARY:x\nEND:VEVENT"), from, to)
    }

    #[test]
    fn dates_go_both_ways() {
        assert_eq!((days(1970, 1, 1), days(2000, 3, 1), days(2027, 1, 1)), (0, 11_017, 20_819));
        for d in (-800_000..800_000).step_by(97) {
            let (y, m, dd) = date(d);
            assert_eq!(days(y, m, dd), d);
        }
        assert_eq!(weekday(days(2027, 1, 1)), 5);
        assert_eq!(days(2026, 14, 1), days(2027, 2, 1));
    }

    #[test]
    fn repeats_are_worked_out() {
        assert_eq!(rule("20200106T090000", "FREQ=WEEKLY;BYDAY=MO,WE", "20270101", "20270110"), ["2027-01-04 09:00", "2027-01-06 09:00"]);
        assert_eq!(rule("20270104T090000", "FREQ=DAILY;COUNT=3", "20270105", "20270201"), ["2027-01-05 09:00", "2027-01-06 09:00"]);
        assert_eq!(rule("20270131T080000", "FREQ=MONTHLY", "20270101", "20270601"), ["2027-01-31 08:00", "2027-03-31 08:00", "2027-05-31 08:00"]);
        assert_eq!(rule("20200131T080000", "FREQ=MONTHLY;BYDAY=-1FR", "20270101", "20270301"), ["2027-01-29 08:00", "2027-02-26 08:00"]);
        assert_eq!(rule("20200101T080000", "FREQ=MONTHLY;BYMONTHDAY=-1", "20270201", "20270315"), ["2027-02-28 08:00"]);
        assert_eq!(rule("20200102T080000", "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1", "20270201", "20270315"), ["2027-02-01 08:00", "2027-03-01 08:00"]);
        assert_eq!(rule("20200229", "FREQ=YEARLY", "20270101", "20290101"), ["2028-02-29 00:00"]);
        assert_eq!(rule("20261228T100000", "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU;WKST=MO", "20261228", "20270120"), ["2026-12-28 10:00", "2027-01-03 10:00", "2027-01-11 10:00", "2027-01-17 10:00"]);
        assert_eq!(rule("20270104T090000", "FREQ=DAILY;UNTIL=20270106", "20270101", "20270201").len(), 3);
        assert_eq!(rule("20270104T090000", "FREQ=DAILY;UNTIL=20270106T080000Z", "20270101", "20270201").len(), 2);
    }

    #[test]
    fn zones_follow_summer_time() {
        let weekly = "BEGIN:VEVENT\nUID:a\nDTSTART;TZID=America/New_York:20270305T090000\nDTEND;TZID=America/New_York:20270305T100000\nRRULE:FREQ=WEEKLY\nEXDATE;TZID=America/New_York:20270319T090000\nSUMMARY:x\nEND:VEVENT";
        assert_eq!(starts(weekly, "20270301", "20270327"), ["2027-03-05 14:00", "2027-03-12 14:00", "2027-03-26 13:00"]);
        // One repeat moved, another cancelled.
        let moved = format!("{weekly}\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID;TZID=America/New_York:20270312T090000\nDTSTART;TZID=America/New_York:20270312T110000\nSUMMARY:x\nEND:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20270326T130000Z\nDTSTART:20270326T130000Z\nSTATUS:CANCELLED\nEND:VEVENT");
        assert_eq!(starts(&moved, "20270301", "20270327"), ["2027-03-05 14:00", "2027-03-12 16:00"]);
    }

    #[test]
    fn odd_files_do_no_harm() {
        for bad in ["", "<html>no</html>", "BEGIN:VCALENDA", "ééééééééééééééé"] {
            assert!(read(bad, 0, 1, 0, |t| t).is_err());
        }
        let odd = file("BEGIN:VEVENT\nDTSTART:2027\nRRULE:FREQ=SECONDLY\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART;X=\"a:b\":20270102T100000\nSUMMARY:One\\, two\\nthr\n ee\nBEGIN:VALARM\nSUMMARY:no\nDURATION:PT5M\nEND:VALARM\nDURATION:PT1H30M\nRRULE:FREQ=MONTHLY;BYDAY=é\nEND:VEVENT\nEND:END\nEND:VEVENT");
        let found = read(&odd, at("20270101"), at("20270110"), at("20270101"), |t| t).unwrap().events;
        assert_eq!(found, [Event { start: at("20270102T100000"), end: at("20270102T113000"), all_day: false, title: "One, two three".into() }]);
    }

    #[test]
    fn the_right_event_is_next() {
        let now = at("20270101T205500");
        let mut a = Agenda::sample(now);
        assert_eq!(a.next(now).unwrap().title, "Film night");
        assert_eq!(a.due(now), Some("Film night in 5 min".into()));
        assert_eq!(a.due(now + 60), None);
        assert_eq!(a.next(at("20270101T213000")).unwrap().title, "Coffee with Sam");
        assert_eq!(a.next(at("20270104T120000")).unwrap().title, "Guitar lesson");
        assert!(a.busy(days(2027, 1, 4)) && !a.busy(days(2027, 1, 3)) && !a.busy(days(2027, 1, 6)));
        let e = &a.events[1];
        assert_eq!((e.day(now), e.hours()), ("Tomorrow".into(), "10:00 - 11:00".into()));
        assert_eq!(a.events[4].day(now), "Thu 7 Jan");
    }

    #[test]
    fn time_zone_seasons_count_against_the_file_budget() {
        let cost = |kind: &str| {
            let body = format!("BEGIN:VTIMEZONE\nBEGIN:{kind}\nEND:{kind}\nEND:VTIMEZONE");
            read(&file(&body), 0, DAY, 0, |t| t).unwrap();
            50_000_000 - LEFT.get()
        };
        assert!(cost("STANDARD") > cost("UNKNOWN"));
        assert_eq!(cost("STANDARD"), cost("DAYLIGHT"));
    }

    #[test]
    fn long_uids_still_match_exactly() {
        let id = "u".repeat(200_000);
        let dates = "20270102,".repeat(10_000);
        let e = format!("BEGIN:VEVENT\nUID:{id}a\nDTSTART:20270101\nRDATE:{dates}\nEND:VEVENT");
        let cancel = |suffix| format!("BEGIN:VEVENT\nUID:{id}{suffix}\nRECURRENCE-ID:20270102\nSTATUS:CANCELLED\nEND:VEVENT");
        assert_eq!(starts(&format!("{e}\n{}", cancel("a")), "20270101", "20270103"), ["2027-01-01 00:00"]);
        assert_eq!(starts(&format!("{e}\n{}", cancel("b")), "20270101", "20270103").len(), 2);
    }

    #[test]
    fn past_repeats_leave_room_for_reminders() {
        let mut body = String::new();
        for i in 0..32 {
            body += &format!("BEGIN:VEVENT\nDTSTART:20261201\nRRULE:FREQ=DAILY;COUNT=32\nSUMMARY:Past {i}\nEND:VEVENT\n");
        }
        body += "BEGIN:VEVENT\nDTSTART:20270102T100000\nSUMMARY:Meeting\nEND:VEVENT";
        let now = at("20270102T095500");
        let reading = read(&file(&body), at("20261201"), at("20270201"), now, |t| t).unwrap();
        assert!(reading.limited && reading.events.len() == 1000);
        let mut agenda = Agenda { events: reading.events, ..Default::default() };
        assert_eq!(agenda.due(now).as_deref(), Some("Meeting in 5 min"));
    }

    #[test]
    fn costly_events_do_not_hide_the_rest() {
        let numbers = (1..=62).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
        let costly = format!("BEGIN:VEVENT\nDTSTART:19000101\nRRULE:FREQ=WEEKLY;COUNT=99999999;BYMONTH={numbers};BYMONTHDAY={numbers};BYSETPOS={numbers}\nEND:VEVENT");
        let many = format!("BEGIN:VEVENT\nDTSTART:20270101\nRDATE:{}\nEND:VEVENT", "20270102,".repeat(60_000));
        for odd in [costly, many] {
            let body = format!("{odd}\nBEGIN:VEVENT\nDTSTART:20270102\nSUMMARY:Keep\nEND:VEVENT");
            let now = at("20270101");
            let reading = read(&file(&body), now, at("20270201"), now, |t| t).unwrap();
            assert!(reading.limited);
            assert_eq!(reading.events.len(), 1);
            assert_eq!(reading.events[0].title, "Keep");
        }
    }

    #[test]
    fn a_hostile_calendar_cannot_hold_things_up() {
        let (from, to) = (at("20270101"), at("20270301"));
        let event = |rule: &str, more: &str| format!("BEGIN:VEVENT\nUID:a\nDTSTART;TZID=America/New_York:19000101T090000\n{rule}\n{more}\nSUMMARY:x\nEND:VEVENT\n");
        let days = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].join(",");
        let months = "1,2,3,4,5,6,7,8,9,10,11,12,".repeat(50);
        let tries = [
            ("counted from long ago", file(&event("RRULE:FREQ=DAILY;COUNT=99999999", "").repeat(40_000))),
            ("long lists", file(&event(&format!("RRULE:FREQ=YEARLY;COUNT=99999999;BYMONTH={months};BYDAY={};BYSETPOS={}", vec![days.as_str(); 100].join(","), "-9223372036854775808,9223372036854775807,1,".repeat(50)), "").repeat(3000))),
            ("long overlapping events", file(&event("RRULE:FREQ=DAILY", "DURATION:P400D").repeat(40_000))),
            ("many exceptions", file(&event("RRULE:FREQ=DAILY", &format!("EXDATE;TZID=America/New_York:{}", "20270101T090000,".repeat(1_000_000))))),
            ("a long zone name", file(&event("", &format!("EXDATE;TZID={}:{}", "z".repeat(1_000_000), "20270101T090000,".repeat(500_000))))),
            ("many zones", file(&format!("{}{}", "BEGIN:VTIMEZONE\nTZID:a\nBEGIN:STANDARD\nEND:STANDARD\nEND:VTIMEZONE\n".repeat(50_000), event("", "").repeat(50_000)))),
            ("empty lines", file(&"\n".repeat(10_000_000))),
        ];
        for (name, text) in tries {
            let began = std::time::Instant::now();
            let found = read(&text, from, to, from, |t| t).map(|e| e.events.len());
            println!("{name}: {found:?} in {:?}", began.elapsed());
            assert!(began.elapsed().as_secs() < 20, "{name}: {:?}", began.elapsed());
        }
    }

    #[test]
    fn a_large_calendar_is_quick() {
        let one = "BEGIN:VEVENT\nUID:a\nDTSTART;TZID=America/New_York:20100305T090000\nRRULE:FREQ=WEEKLY\nSUMMARY:x\nEND:VEVENT\n";
        let began = std::time::Instant::now();
        assert!(!read(&file(&one.repeat(3000)), at("20270101"), at("20270301"), at("20270101"), |t| t).unwrap().events.is_empty());
        assert!(began.elapsed().as_secs() < 10, "{:?}", began.elapsed());
    }
}
