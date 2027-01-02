//! Radarr (movies) and Sonarr (shows): what is downloading, what is coming up, and asking for more.
//! Talks only to the two servers typed into the settings. Posters for search results come from the
//! picture sites those servers name (TMDB and TheTVDB), which are never sent a key.
use crate::web::{self, Url};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Data::Json::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const MOVIES: usize = 0;
pub const SHOWS: usize = 1;
pub const NAMES: [&str; 2] = ["Radarr", "Sonarr"];
/// Sonarr's words for which episodes to get, and ours.
pub const EPISODES: [(&str, &str); 5] =
    [("all", "All episodes"), ("firstSeason", "First season"), ("latestSeason", "Latest season"), ("future", "New episodes only"), ("pilot", "First episode")];
/// Size of a poster in pixels.
pub const POSTER: (u32, u32) = (120, 180);
const MOST: usize = 12;

// ---------- keys ----------

fn blob(bytes: &mut [u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_mut_ptr() }
}

fn taken(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        bytes
    }
}

/// Encrypts a key so that only this Windows account can read it.
pub fn seal(key: &str) -> Option<String> {
    let (mut bytes, mut out) = (key.as_bytes().to_vec(), CRYPT_INTEGER_BLOB::default());
    unsafe { CryptProtectData(&blob(&mut bytes), w!("Synorama"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()? };
    Some(taken(out).iter().map(|b| format!("{b:02x}")).collect())
}

pub fn unseal(hex: &str) -> Option<String> {
    let mut bytes: Vec<u8> = hex.as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect::<Option<_>>()?;
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptUnprotectData(&blob(&mut bytes), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()? };
    String::from_utf8(taken(out)).ok()
}

/// Keys are 32 letters and digits; anything else could not be one.
pub fn key_looks_right(key: &str) -> bool {
    (16..=128).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

// ---------- what is known ----------

/// As saved in the settings.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Server {
    /// Empty when this server is not used.
    pub address: String,
    pub sealed: String,
    /// 0 until one is chosen.
    pub quality: i32,
    pub folder: String,
}

impl Server {
    pub fn used(&self) -> bool {
        !self.address.is_empty()
    }
}

#[derive(Clone, Default, Debug)]
pub struct Choices {
    version: String,
    pub qualities: Vec<(i32, String)>,
    pub folders: Vec<String>,
}

impl Choices {
    /// The saved quality, or a sensible one: servers list "Any" first, which accepts very poor copies.
    pub fn quality(&self, saved: i32) -> Option<&(i32, String)> {
        let named = |part: &str| self.qualities.iter().find(|q| q.1.to_lowercase().contains(part));
        self.qualities.iter().find(|q| q.0 == saved).or_else(|| named("hd-1080p")).or_else(|| named("1080")).or(self.qualities.first())
    }

    pub fn folder<'a>(&'a self, saved: &str) -> Option<&'a String> {
        self.folders.iter().find(|f| *f == saved).or(self.folders.first())
    }
}

#[derive(Clone, Default, Debug)]
pub enum Link {
    #[default]
    Unknown,
    Fine(Choices),
    Trouble(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub title: String,
    pub detail: String,
    /// 0..1
    pub done: f32,
    pub state: String,
    pub stuck: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Coming {
    /// Sorts by time.
    order: i64,
    pub when: String,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Ready,
    Owned,
    Sending,
    Done,
    Failed(String),
}

#[derive(Clone)]
pub struct Found {
    pub which: usize,
    pub title: String,
    pub year: i32,
    pub step: Step,
    pub poster: Option<IWICBitmapSource>,
    /// What the server said about it, to be sent back when asking for it.
    body: String,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum View {
    #[default]
    Activity,
    Requests,
    Coming,
}

pub const VIEWS: [(View, &str); 3] = [(View::Activity, "Activity"), (View::Requests, "Requests"), (View::Coming, "Coming up")];

type Outcome<T> = std::result::Result<T, String>;

/// Something finished: (number, show or movie, episode).
type Ready = (i64, String, String);

enum Answer {
    Finished(Look),
    Checked(usize, Outcome<Choices>),
    Queue(usize, Outcome<Vec<Download>>),
    Coming(usize, Outcome<Vec<Coming>>),
    History(usize, Outcome<Vec<Ready>>),
    Found(u32, Vec<Found2>, Option<String>),
    Poster(u32, usize, Vec<u8>),
    Added(u32, usize, Outcome<()>),
}

/// A result on its way between threads, before its picture is there.
struct Found2 {
    which: usize,
    title: String,
    year: i32,
    owned: bool,
    poster: String,
    body: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Check,
    Queue,
    Coming,
    History,
}

enum Ask {
    Look(u32, Look, [Server; 2]),
}

enum Want {
    Search(u32, String, [Server; 2]),
    Add { search: u32, index: usize, which: usize, server: Box<Server>, body: String, episodes: &'static str },
}

#[derive(Default)]
pub struct Library {
    pub servers: [Server; 2],
    pub links: [Link; 2],
    pub view: View,
    pub downloads: [Vec<Download>; 2],
    pub coming: [Vec<Coming>; 2],
    pub text: String,
    pub searching: bool,
    pub searched: String,
    pub trouble: String,
    pub found: Vec<Found>,
    pub picked: usize,
    pub episodes: usize,
    /// Changes with the servers, so that late answers from old ones are dropped.
    age: u32,
    search: Arc<AtomicU32>,
    asked: [Option<Instant>; 4],
    pending: [bool; 4],
    queue_known: [bool; 2],
    coming_known: [bool; 2],
    /// The newest finished download that has been seen.
    newest: [Option<i64>; 2],
    used: Option<Instant>,
    answers: Arc<Mutex<Vec<(u32, Answer)>>>,
    main: isize,
    message: u32,
    looks: Option<Sender<Ask>>,
    wants: Option<Sender<Want>>,
}

impl Library {
    pub fn start(main: HWND, message: u32, servers: [Server; 2], episodes: &str) -> Library {
        let episodes = EPISODES.iter().position(|e| e.0 == episodes).unwrap_or(0);
        let mut library = Library { servers, episodes, main: main.0 as isize, message, ..Default::default() };
        library.wake();
        library
    }

    pub fn used(&self) -> bool {
        self.servers.iter().any(Server::used)
    }

    /// The threads exist only for people who use this.
    fn wake(&mut self) {
        if !self.used() || self.looks.is_some() || self.main == 0 {
            return;
        }
        let (answers, main, message) = (self.answers.clone(), self.main, self.message);
        let tell = move |age: u32, a: Answer| {
            if let Ok(mut all) = answers.lock() {
                all.push((age, a));
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(main as _)), message, WPARAM(0), LPARAM(0));
            }
        };
        let (looks, inbox) = channel::<Ask>();
        let say = tell.clone();
        std::thread::spawn(move || {
            while let Ok(Ask::Look(age, look, servers)) = inbox.recv() {
                // Side by side, so a server that is off does not hold up the other.
                std::thread::scope(|s| {
                    for (i, server) in servers.iter().enumerate().filter(|(_, s)| s.used()) {
                        let say = say.clone();
                        s.spawn(move || {
                            say(
                                age,
                                match look {
                                    Look::Check => Answer::Checked(i, check(i, server)),
                                    Look::Queue => Answer::Queue(i, queue(i, server)),
                                    Look::Coming => Answer::Coming(i, coming(i, server)),
                                    Look::History => Answer::History(i, history(i, server)),
                                },
                            )
                        });
                    }
                });
                say(age, Answer::Finished(look));
            }
        });
        let (wants, inbox) = channel::<Want>();
        let latest = self.search.clone();
        std::thread::spawn(move || {
            while let Ok(want) = inbox.recv() {
                match want {
                    Want::Search(number, text, servers) => {
                        if latest.load(Ordering::Relaxed) != number {
                            continue;
                        }
                        let (found, trouble) = search(&text, &servers);
                        let posters: Vec<String> = found.iter().map(|f| f.poster.clone()).collect();
                        say_found(&tell, number, found, trouble);
                        let (tell, latest) = (tell.clone(), latest.clone());
                        std::thread::spawn(move || posters_for(posters, |i, pixels| {
                            let current = latest.load(Ordering::Relaxed) == number;
                            if let (true, Some(pixels)) = (current, pixels) {
                                tell(0, Answer::Poster(number, i, pixels));
                            }
                            current
                        }));
                    }
                    Want::Add { search, index, which, server, body, episodes } => tell(0, Answer::Added(search, index, add(which, &server, &body, episodes))),
                }
            }
        });
        (self.looks, self.wants) = (Some(looks), Some(wants));
    }

    /// A server was added, changed or removed.
    pub fn set_server(&mut self, which: usize, server: Server) {
        self.servers[which] = server;
        self.links[which] = Link::Unknown;
        self.downloads[which].clear();
        self.coming[which].clear();
        (self.queue_known[which], self.coming_known[which], self.newest[which]) = (false, false, None);
        self.age += 1;
        self.asked = [None; 4];
        self.pending = [false; 4];
        self.forget_search();
        self.wake();
    }

    fn ask(&mut self, look: Look) {
        // A slow server must not build up minutes of stale polls in the channel.
        if let Some(looks) = self.looks.as_ref().filter(|_| !self.pending[look as usize]) {
            self.asked[look as usize] = Some(Instant::now());
            self.pending[look as usize] = looks.send(Ask::Look(self.age, look, self.servers.clone())).is_ok();
        }
    }

    /// Called every second. `showing` is set while the page is open. Often is only for what is on screen.
    pub fn keep_fresh(&mut self, showing: bool, messages: bool) {
        if !self.used() {
            return;
        }
        if showing {
            self.used = Some(Instant::now());
        } else if self.used.is_some_and(|t| t.elapsed().as_secs() > 180) {
            // Gives the posters' memory back.
            self.used = None;
            self.forget_search();
        }
        let due = |last: Option<Instant>, seconds: u64| last.is_none_or(|t| t.elapsed() >= Duration::from_secs(seconds));
        let bad = (0..2).any(|i| self.servers[i].used() && !matches!(self.links[i], Link::Fine(_)));
        if due(self.asked[Look::Check as usize], if bad { if showing { 20 } else { 120 } } else { 6 * 3600 }) {
            self.ask(Look::Check);
        }
        if showing && self.view == View::Activity && due(self.asked[Look::Queue as usize], 4) {
            self.ask(Look::Queue);
        }
        if showing && self.view == View::Coming && due(self.asked[Look::Coming as usize], 600) {
            self.ask(Look::Coming);
        }
        if messages && due(self.asked[Look::History as usize], 60) {
            self.ask(Look::History);
        }
    }

    /// Takes in what has arrived. Returns a message when downloads have finished.
    pub fn collect(&mut self, f: &crate::draw::Factories) -> Option<String> {
        let new = self.answers.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default();
        let mut ready = Vec::new();
        for (age, answer) in new {
            let old = age != self.age;
            match answer {
                Answer::Finished(_) | Answer::Checked(..) | Answer::Queue(..) | Answer::Coming(..) | Answer::History(..) if old => {}
                Answer::Finished(look) => self.pending[look as usize] = false,
                Answer::Checked(i, a) => {
                    self.links[i] = match a {
                        Ok(c) => Link::Fine(c),
                        Err(why) => Link::Trouble(why),
                    }
                }
                Answer::Queue(i, Ok(list)) => (self.downloads[i], self.queue_known[i]) = (list, true),
                Answer::Coming(i, Ok(list)) => (self.coming[i], self.coming_known[i]) = (list, true),
                Answer::Queue(i, Err(why)) => self.links[i] = Link::Trouble(why),
                Answer::Coming(i, Err(why)) => {
                    self.links[i] = Link::Trouble(why);
                    self.asked[Look::Coming as usize] = None;
                }
                Answer::History(i, Ok(all)) => {
                    let top = all.iter().map(|r| r.0).max().unwrap_or(0);
                    // The first look only sets the starting point.
                    if let Some(seen) = self.newest[i] {
                        ready.extend(all.into_iter().filter(|r| r.0 > seen));
                    }
                    self.newest[i] = Some(self.newest[i].unwrap_or(0).max(top));
                }
                Answer::History(..) => {}
                Answer::Found(number, list, trouble) if number == self.search.load(Ordering::Relaxed) => {
                    self.searching = false;
                    self.trouble = trouble.unwrap_or_default();
                    self.found = list
                        .into_iter()
                        .map(|x| Found { which: x.which, title: x.title, year: x.year, step: if x.owned { Step::Owned } else { Step::Ready }, poster: None, body: x.body })
                        .collect();
                }
                Answer::Poster(number, i, pixels) if number == self.search.load(Ordering::Relaxed) => {
                    if let Some(found) = self.found.get_mut(i) {
                        found.poster = unsafe { f.wic.CreateBitmapFromMemory(POSTER.0, POSTER.1, &GUID_WICPixelFormat32bppPBGRA, POSTER.0 * 4, &pixels) }.ok().and_then(|b| b.cast().ok());
                    }
                }
                Answer::Added(number, i, outcome) if number == self.search.load(Ordering::Relaxed) => {
                    if let Some(found) = self.found.get_mut(i) {
                        found.step = match outcome {
                            Ok(()) => Step::Done,
                            Err(why) => Step::Failed(why),
                        };
                    }
                }
                _ => {}
            }
        }
        announce(&ready)
    }

    fn forget_search(&mut self) {
        self.search.fetch_add(1, Ordering::Relaxed);
        (self.searching, self.picked) = (false, 0);
        self.found = Vec::new();
        self.text.clear();
        self.searched.clear();
        self.trouble.clear();
    }

    pub fn type_text(&mut self, more: &str) {
        self.view = View::Requests;
        for c in more.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !c.is_control()) {
            if self.text.chars().count() < 80 {
                self.text.push(c);
            }
        }
    }

    /// The typed text has been searched for already.
    pub fn settled(&self) -> bool {
        !self.text.trim().is_empty() && self.text.trim() == self.searched && self.trouble.is_empty()
    }

    pub fn find(&mut self) {
        let text = self.text.trim().to_string();
        if let (false, Some(wants)) = (text.is_empty(), &self.wants) {
            let number = self.search.fetch_add(1, Ordering::Relaxed) + 1;
            let _ = wants.send(Want::Search(number, text.clone(), self.servers.clone()));
            (self.searching, self.searched, self.picked) = (true, text, 0);
            self.found = Vec::new();
            self.trouble.clear();
        }
    }

    /// Asks the server to get the picked movie or show. Once is enough.
    pub fn request(&mut self) {
        let (Some(wants), Some(found)) = (&self.wants, self.found.get_mut(self.picked)) else { return };
        if !matches!(found.step, Step::Ready | Step::Failed(_)) {
            return;
        }
        found.step = Step::Sending;
        let _ = wants.send(Want::Add {
            search: self.search.load(Ordering::Relaxed),
            index: self.picked,
            which: found.which,
            server: Box::new(self.servers[found.which].clone()),
            body: found.body.clone(),
            episodes: EPISODES[self.episodes].0,
        });
    }

    /// Stuck downloads first, then the ones closest to done.
    pub fn activity(&self) -> Vec<&Download> {
        let mut all: Vec<&Download> = self.downloads.iter().flatten().collect();
        all.sort_by(|a, b| b.stuck.cmp(&a.stuck).then(b.done.total_cmp(&a.done)));
        all
    }

    pub fn upcoming(&self) -> Vec<&Coming> {
        let mut all: Vec<&Coming> = self.coming.iter().flatten().collect();
        all.sort_by_key(|c| c.order);
        all
    }

    /// Why a list may be empty or incomplete.
    pub fn problem(&self) -> Option<String> {
        (0..2).filter(|i| self.servers[*i].used()).find_map(|i| match &self.links[i] {
            Link::Trouble(why) => Some(format!("{}: {why}", NAMES[i])),
            _ => None,
        })
    }

    /// Every server in use has answered for this view.
    pub fn known(&self) -> bool {
        let known = if self.view == View::Coming { self.coming_known } else { self.queue_known };
        (0..2).all(|i| !self.servers[i].used() || known[i])
    }

    pub fn quality_name(&self, which: usize) -> String {
        match &self.links[which] {
            Link::Fine(c) => c.quality(self.servers[which].quality).map(|q| q.1.clone()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// For the settings window.
    pub fn status(&self, which: usize) -> String {
        let s = &self.servers[which];
        if !s.used() {
            return "Not connected".into();
        }
        let place = Url::parse(&s.address);
        match &self.links[which] {
            Link::Unknown => "Connecting...".into(),
            Link::Trouble(why) => why.clone(),
            Link::Fine(_) => format!("Connected to {}", place.map(|u| u.host).unwrap_or_default()),
        }
    }

    /// Made-up contents for --snapshot.
    pub fn sample() -> Library {
        let d = |title: &str, detail: &str, done: f32, state: &str, stuck: bool| Download { title: title.into(), detail: detail.into(), done, state: state.into(), stuck };
        let c = |when: &str, title: &str, detail: &str| Coming { order: 0, when: when.into(), title: title.into(), detail: detail.into() };
        let f = |which, title: &str, year, step| Found { which, title: title.into(), year, step, poster: None, body: String::new() };
        let choices = Choices { version: "6".into(), qualities: vec![(1, "Any".into()), (4, "HD-1080p".into())], folders: vec!["/media/movies".into()] };
        Library {
            servers: [(); 2].map(|_| Server { address: "http://nas:7878".into(), ..Default::default() }),
            links: [Link::Fine(choices.clone()), Link::Fine(choices)],
            downloads: [
                vec![d("The Lighthouse Keeper", "2024", 0.72, "12 min", false), d("A Film With a Rather Long Name Indeed", "2019", 0.08, "2 h 5 min", false)],
                vec![d("Harbour", "S02E05", 1.0, "No files found are eligible for import", true), d("Night Trains", "Season 1  ·  8 episodes", 0.4, "Paused", false)],
            ],
            coming: [vec![c("Fri 15 Jan", "The Lighthouse Keeper", "Digital")], vec![c("Today 21:00", "Harbour", "S02E06"), c("Tomorrow 20:30", "Night Trains", "S01E09"), c("Mon 18:00", "Harbour", "S02E07")]],
            queue_known: [true; 2],
            coming_known: [true; 2],
            text: "light".into(),
            searched: "light".into(),
            found: vec![
                f(0, "The Lighthouse Keeper", 2024, Step::Owned),
                f(1, "Light Years", 2022, Step::Ready),
                f(0, "First Light", 2015, Step::Done),
                f(1, "Lightning Season", 2020, Step::Ready),
                f(0, "Out of the Light", 1998, Step::Ready),
                f(0, "Lights", 2001, Step::Ready),
            ],
            picked: 1,
            ..Default::default()
        }
    }
}

fn say_found(tell: &impl Fn(u32, Answer), number: u32, found: Vec<Found2>, trouble: Option<String>) {
    tell(0, Answer::Found(number, found, trouble));
}

/// One line for everything that finished since the last look.
fn announce(ready: &[Ready]) -> Option<String> {
    let (_, title, detail) = ready.first()?;
    Some(if ready.len() == 1 {
        if detail.is_empty() { format!("{title} is ready") } else { format!("{title} {detail} is ready") }
    } else if ready.iter().all(|r| r.1 == *title) && !detail.is_empty() {
        format!("{title}: {} new episodes", ready.len())
    } else {
        format!("{} downloads are ready", ready.len())
    })
}

// ---------- talking to the servers ----------

/// Apply the same rule to the connect window and to addresses saved by earlier versions.
pub fn server_url(address: &str) -> Outcome<Url> {
    let address = address.trim();
    let invalid = "That address does not look right. It should be like http://192.168.1.20:7878";
    let url = Url::parse(address).ok_or(invalid)?;
    if !url.exposed() {
        return Ok(url);
    }
    if !address.contains("://") {
        return Url::parse(&format!("https://{address}")).ok_or_else(|| invalid.into());
    }
    Err("Use https:// for a server outside your home network".into())
}

/// Sends one request and explains what went wrong in plain words.
fn call(which: usize, server: &Server, method: PCWSTR, path: &str, body: Option<&str>) -> Outcome<String> {
    let url = server_url(&server.address)?;
    let key = unseal(&server.sealed).filter(|k| key_looks_right(k)).ok_or("The saved key cannot be read. Enter it again")?;
    let headers = format!("X-Api-Key: {key}\r\nAccept: application/json\r\nContent-Type: application/json\r\n");
    // A search makes the server ask other sites first, which can take a while.
    let seconds = if path.contains("/lookup") || body.is_some() { 45 } else { 15 };
    let (status, bytes) = web::send(method, &url, &format!("/api/v3{path}"), &headers, body, seconds, 30_000_000).map_err(|e| match e.code().0 as u32 & 0xffff {
        12175 | 12169 | 12044 => "Its security certificate is not trusted".to_string(),
        12002 => "It took too long to answer".into(),
        _ => "Could not be reached".into(),
    })?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    match status {
        200..=299 => Ok(text),
        300..=399 => Err("That address sends visitors elsewhere. Try https".into()),
        401 | 403 => Err("The key was not accepted".into()),
        404 => Err(format!("{} was not found at that address", NAMES[which])),
        400 => Err(complaint(&text).unwrap_or("The server refused that".into())),
        _ => Err(format!("The server had a problem ({status})")),
    }
}

/// The reason in a refusal, which comes as a list or a single object.
fn complaint(text: &str) -> Option<String> {
    let text = HSTRING::from(text);
    let o = JsonArray::Parse(&text).and_then(|a| a.GetObjectAt(0)).or_else(|_| JsonObject::Parse(&text)).ok()?;
    [string(&o, "errorMessage"), string(&o, "message")].into_iter().find(|s| !s.is_empty())
}

fn string(o: &JsonObject, name: &str) -> String {
    o.GetNamedString(&HSTRING::from(name)).map(|s| s.to_string()).unwrap_or_default()
}

fn number(o: &JsonObject, name: &str) -> f64 {
    o.GetNamedNumber(&HSTRING::from(name)).unwrap_or(0.0)
}

fn yes(o: &JsonObject, name: &str) -> bool {
    o.GetNamedBoolean(&HSTRING::from(name)).unwrap_or(false)
}

fn inside(o: &JsonObject, name: &str) -> Option<JsonObject> {
    o.GetNamedObject(&HSTRING::from(name)).ok()
}

fn list(text: &str) -> Outcome<Vec<JsonObject>> {
    let text = HSTRING::from(text);
    // Long lists come in pages, with the entries under "records".
    let array = JsonArray::Parse(&text).or_else(|_| JsonObject::Parse(&text)?.GetNamedArray(h!("records"))).map_err(|_| "Something else is at that address".to_string())?;
    Ok((0..array.Size().unwrap_or(0)).filter_map(|i| array.GetObjectAt(i).ok()).collect())
}

fn root_folders(text: &str) -> Outcome<Vec<String>> {
    Ok(list(text)?.iter().map(|f| string(f, "path")).filter(|p| !p.is_empty() && !p.contains(char::is_control)).collect())
}

fn check(which: usize, server: &Server) -> Outcome<Choices> {
    let text = call(which, server, w!("GET"), "/system/status", None)?;
    let about = JsonObject::Parse(&HSTRING::from(text)).map_err(|_| format!("{} was not found at that address", NAMES[which]))?;
    let name = string(&about, "appName");
    if name != NAMES[which] {
        return Err(if name.is_empty() { format!("{} was not found at that address", NAMES[which]) } else { format!("That is {name}, not {}", NAMES[which]) });
    }
    let qualities = list(&call(which, server, w!("GET"), "/qualityprofile", None)?)?;
    let folders = root_folders(&call(which, server, w!("GET"), "/rootfolder", None)?)?;
    Ok(Choices {
        version: string(&about, "version"),
        qualities: qualities.iter().map(|q| (number(q, "id") as i32, string(q, "name"))).collect(),
        folders,
    })
}

fn episode(o: &JsonObject) -> String {
    format!("S{:02}E{:02}", number(o, "seasonNumber") as i32, number(o, "episodeNumber") as i32)
}

fn queue(which: usize, server: &Server) -> Outcome<Vec<Download>> {
    let more = if which == MOVIES { "includeMovie=true&includeUnknownMovieItems=true" } else { "includeSeries=true&includeEpisode=true&includeUnknownSeriesItems=true" };
    read_queue(&call(which, server, w!("GET"), &format!("/queue?page=1&pageSize=200&{more}"), None)?)
}

fn read_queue(text: &str) -> Outcome<Vec<Download>> {
    let mut out: Vec<(String, usize, Download)> = Vec::new();
    for o in list(text)? {
        let id = string(&o, "downloadId");
        // A whole season is one download, listed once for each episode.
        if let Some((_, episodes, d)) = out.iter_mut().find(|d| !id.is_empty() && d.0 == id) {
            *episodes += 1;
            d.detail = format!("Season {}  ·  {episodes} episodes", number(&o, "seasonNumber").max(inside(&o, "episode").map_or(0.0, |e| number(&e, "seasonNumber"))) as i32);
            continue;
        }
        let (title, detail) = match (inside(&o, "movie"), inside(&o, "series")) {
            (Some(m), _) => (string(&m, "title"), format!("{}", number(&m, "year") as i32)),
            (_, Some(s)) => (string(&s, "title"), inside(&o, "episode").map(|e| episode(&e)).unwrap_or_default()),
            _ => (string(&o, "title"), String::new()),
        };
        let (size, left) = (number(&o, "size"), number(&o, "sizeleft"));
        let (status, state) = (string(&o, "status").to_lowercase(), string(&o, "trackedDownloadState"));
        let warned = matches!(string(&o, "trackedDownloadStatus").to_lowercase().as_str(), "warning" | "error");
        let stuck = warned || matches!(status.as_str(), "failed" | "warning" | "downloadclientunavailable") || state == "importBlocked";
        let words = if stuck {
            let first = o.GetNamedArray(h!("statusMessages")).and_then(|a| a.GetObjectAt(0)).and_then(|m| m.GetNamedArray(h!("messages"))?.GetStringAt(0)).map(|s| s.to_string());
            Some(string(&o, "errorMessage")).filter(|s| !s.is_empty()).or(first.ok()).filter(|s| !s.is_empty()).unwrap_or(match status.as_str() {
                "downloadclientunavailable" => "The download program cannot be reached".into(),
                _ => "Needs a look".into(),
            })
        } else {
            match (status.as_str(), state.as_str()) {
                (_, "importing" | "importPending") | ("completed", _) => "Adding to library".into(),
                ("paused", _) => "Paused".into(),
                ("queued", _) => "Waiting its turn".into(),
                ("delay", _) => "Waiting for a better copy".into(),
                _ => remaining(&string(&o, "timeleft")),
            }
        };
        // The activity page measures and draws both strings on every frame.
        let title = title.chars().take(512).collect();
        let state = words.chars().take(512).collect();
        out.push((id, 1, Download { title, detail, done: if size > 0.0 { (1.0 - left / size).clamp(0.0, 1.0) as f32 } else { 0.0 }, state, stuck }));
    }
    Ok(out.into_iter().map(|d| d.2).collect())
}

/// "1.02:03:04" is a day, two hours, three minutes and four seconds.
fn remaining(text: &str) -> String {
    let (days, clock) = text.split_once('.').filter(|(d, _)| !d.contains(':')).unwrap_or(("0", text));
    let mut parts = clock.split(':').map(|p| p.split('.').next().unwrap_or("").parse::<u32>().ok());
    let (Ok(d), Some(Some(h)), Some(Some(m))) = (days.parse::<u32>(), parts.next(), parts.next()) else { return String::new() };
    match (d, h, m) {
        (0, 0, 0) => "Under a minute".into(),
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

// Days since 1970, for comparing dates.
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

fn day_of(t: &SYSTEMTIME) -> i64 {
    day_number(t.wYear as i64, t.wMonth as i64, t.wDay as i64)
}

fn read_time(text: &str) -> Option<SYSTEMTIME> {
    let n = |range: std::ops::Range<usize>| text.get(range)?.parse::<u16>().ok();
    let t = SYSTEMTIME { wYear: n(0..4)?, wMonth: n(5..7)?, wDay: n(8..10)?, wHour: n(11..13).unwrap_or(0), wMinute: n(14..16).unwrap_or(0), ..Default::default() };
    ((1..=12).contains(&t.wMonth) && (1..=31).contains(&t.wDay)).then_some(t)
}

fn to_local(t: &SYSTEMTIME) -> SYSTEMTIME {
    let mut out = SYSTEMTIME::default();
    match unsafe { SystemTimeToTzSpecificLocalTime(None, t, &mut out) } {
        Ok(()) => out,
        Err(_) => *t,
    }
}

/// "Today 21:00", "Fri 21:00" within a week, "Fri 15 Jan" after that.
fn when(t: &SYSTEMTIME, today: i64, clock: bool) -> String {
    let day = day_of(t);
    let weekday = &crate::island::DAYS[(day + 4).rem_euclid(7) as usize][..3];
    let name = match day - today {
        0 => "Today".to_string(),
        1 => "Tomorrow".to_string(),
        2..=6 => weekday.to_string(),
        _ => return format!("{weekday} {} {}", t.wDay, &crate::island::MONTHS[(t.wMonth as usize).clamp(1, 12) - 1][..3]),
    };
    if clock { format!("{name} {:02}:{:02}", t.wHour, t.wMinute) } else { name }
}

fn coming(which: usize, server: &Server) -> Outcome<Vec<Coming>> {
    let now = unsafe { GetSystemTime() };
    let date = |t: &SYSTEMTIME| format!("{}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay);
    let mut end = now;
    // A month and a bit ahead. From yesterday, because days start at other times elsewhere.
    (end.wYear, end.wMonth) = if now.wMonth == 12 { (now.wYear + 1, 1) } else { (now.wYear, now.wMonth + 1) };
    end.wDay = end.wDay.min(28);
    let mut start = now;
    if now.wDay > 1 {
        start.wDay -= 1;
    }
    let more = if which == SHOWS { "&includeSeries=true" } else { "" };
    let text = call(which, server, w!("GET"), &format!("/calendar?start={}&end={}{more}", date(&start), date(&end)), None)?;
    read_coming(which, &text, day_of(&unsafe { GetLocalTime() }))
}

fn read_coming(which: usize, text: &str, today: i64) -> Outcome<Vec<Coming>> {
    let mut out = Vec::new();
    for o in list(text)?.iter().filter(|o| !yes(o, "hasFile")) {
        if which == SHOWS {
            let Some(t) = read_time(&string(o, "airDateUtc")).map(|t| to_local(&t)) else { continue };
            let order = (day_of(&t) * 24 + t.wHour as i64) * 60 + t.wMinute as i64;
            out.push(Coming { order, when: when(&t, today, true), title: inside(o, "series").map(|s| string(&s, "title")).unwrap_or_default(), detail: episode(o) });
        } else {
            // Releases have a date but no time of day.
            let first = [("digitalRelease", "Digital"), ("physicalRelease", "On disc"), ("inCinemas", "In cinemas")]
                .iter()
                .filter_map(|(k, name)| Some((read_time(&string(o, k))?, *name)))
                .filter(|(t, _)| day_of(t) >= today)
                .min_by_key(|(t, _)| day_of(t));
            if let Some((t, name)) = first {
                out.push(Coming { order: day_of(&t) * 1440, when: when(&t, today, false), title: string(o, "title"), detail: name.into() });
            }
        }
    }
    out.retain(|c| c.order >= today * 1440);
    Ok(out)
}

fn history(which: usize, server: &Server) -> Outcome<Vec<Ready>> {
    let more = if which == MOVIES { "includeMovie=true" } else { "includeSeries=true&includeEpisode=true" };
    let text = call(which, server, w!("GET"), &format!("/history?page=1&pageSize=40&sortKey=date&sortDirection=descending&{more}"), None)?;
    read_history(&text)
}

fn read_history(text: &str) -> Outcome<Vec<Ready>> {
    Ok(list(text)?
        .iter()
        .filter(|o| string(o, "eventType") == "downloadFolderImported")
        .map(|o| {
            let about = inside(o, "movie").or(inside(o, "series"));
            (number(o, "id") as i64, about.map_or(string(o, "sourceTitle"), |a| string(&a, "title")), inside(o, "episode").map(|e| episode(&e)).unwrap_or_default())
        })
        .collect())
}

fn search(text: &str, servers: &[Server; 2]) -> (Vec<Found2>, Option<String>) {
    let one = |i: usize| {
        servers[i].used().then(|| {
            let path = format!("/{}/lookup?term={}", ["movie", "series"][i], web::encode(text));
            call(i, &servers[i], w!("GET"), &path, None).and_then(|t| read_found(i, &t))
        })
    };
    let (movies, shows) = std::thread::scope(|s| {
        let shows = s.spawn(|| one(SHOWS));
        (one(MOVIES), shows.join().unwrap_or(None))
    });
    let mut trouble = None;
    let mut lists = [movies, shows].into_iter().enumerate().map(|(i, r)| match r {
        Some(Ok(list)) => list,
        Some(Err(why)) => {
            trouble = Some(format!("{}: {why}", NAMES[i]));
            Vec::new()
        }
        None => Vec::new(),
    });
    let (movies, shows) = (lists.next().unwrap_or_default(), lists.next().unwrap_or_default());
    drop(lists);
    (mixed(text, movies, shows), trouble)
}

/// Movies and shows take turns, and an exact name comes first.
fn mixed(text: &str, movies: Vec<Found2>, shows: Vec<Found2>) -> Vec<Found2> {
    let (mut movies, mut shows, mut out) = (movies.into_iter(), shows.into_iter(), Vec::new());
    loop {
        let pair = [movies.next(), shows.next()];
        if pair.iter().all(Option::is_none) || out.len() >= MOST {
            break;
        }
        out.extend(pair.into_iter().flatten());
    }
    let wanted = text.to_lowercase();
    out.sort_by_key(|f| f.title.to_lowercase() != wanted);
    out.truncate(MOST);
    out
}

fn read_found(which: usize, text: &str) -> Outcome<Vec<Found2>> {
    list(text)?
        .iter()
        .take(MOST)
        .map(|o| {
            let images = o.GetNamedArray(h!("images")).map(|a| (0..a.Size().unwrap_or(0)).filter_map(|i| a.GetObjectAt(i).ok()).collect::<Vec<_>>()).unwrap_or_default();
            let image = images.iter().find(|i| string(i, "coverType") == "poster").map(|i| string(i, "remoteUrl")).unwrap_or_default();
            let poster = Some(string(o, "remotePoster")).filter(|p| !p.is_empty()).unwrap_or(image);
            // Things already in the library come with their number there.
            Ok(Found2 { which, title: string(o, "title"), year: number(o, "year") as i32, owned: number(o, "id") > 0.0, poster, body: o.Stringify().map(|s| s.to_string()).unwrap_or_default() })
        })
        .collect()
}

fn order(which: usize, server: &Server, choices: &Choices, body: &str, episodes: &str) -> Outcome<String> {
    let quality = choices.quality(server.quality).ok_or("The server has no quality settings yet")?.0;
    let folder = choices.folder(&server.folder).ok_or(format!("{} has no folder to save to yet", NAMES[which]))?;
    let put = || -> Result<String> {
        let o = JsonObject::Parse(&HSTRING::from(body))?;
        let set = |o: &JsonObject, name: &str, v: JsonValue| o.SetNamedValue(&HSTRING::from(name), &v);
        let (number, text, truth) = (JsonValue::CreateNumberValue, |s: &str| JsonValue::CreateStringValue(&HSTRING::from(s)), JsonValue::CreateBooleanValue);
        set(&o, "qualityProfileId", number(quality as f64)?)?;
        set(&o, "rootFolderPath", text(folder)?)?;
        set(&o, "monitored", truth(true)?)?;
        let options = JsonObject::new()?;
        if which == MOVIES {
            set(&o, "minimumAvailability", text("released")?)?;
            set(&options, "searchForMovie", truth(true)?)?;
        } else {
            set(&o, "seasonFolder", truth(true)?)?;
            set(&options, "monitor", text(episodes)?)?;
            set(&options, "searchForMissingEpisodes", truth(true)?)?;
            if choices.version.starts_with("3.") {
                // The older version insists on a language setting; 1 is the one it comes with.
                set(&o, "languageProfileId", number(1.0)?)?;
            }
        }
        o.SetNamedValue(h!("addOptions"), &options)?;
        Ok(o.Stringify()?.to_string())
    };
    put().map_err(|_| "That result cannot be requested".into())
}

fn add(which: usize, server: &Server, body: &str, episodes: &str) -> Outcome<()> {
    let choices = check(which, server)?;
    let body = order(which, server, &choices, body, episodes)?;
    call(which, server, w!("POST"), ["/movie", "/series"][which], Some(&body)).map(drop)
}

// ---------- posters ----------

/// Only the two sites the servers use for posters, always encrypted, and in a small size.
fn poster_url(address: &str) -> Option<Url> {
    let small = address.replace("image.tmdb.org/t/p/original/", "image.tmdb.org/t/p/w185/");
    Url::parse(&small).filter(|u| u.secure && u.port == 443 && ["image.tmdb.org", "artworks.thetvdb.com"].contains(&u.host.as_str()))
}

fn posters_for(addresses: Vec<String>, mut done: impl FnMut(usize, Option<Vec<u8>>) -> bool) {
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
        if let Ok(wic) = CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) {
            for (i, address) in addresses.iter().enumerate() {
                let picture = poster_url(address)
                    .and_then(|u| web::send(w!("GET"), &u, "", "", None, 10, 5_000_000).ok())
                    .filter(|(status, _)| *status == 200)
                    .and_then(|(_, bytes)| shrink(&wic, &bytes).ok());
                if !done(i, picture) {
                    break;
                }
            }
        }
        CoUninitialize();
    }
}

fn shrink(wic: &IWICImagingFactory, bytes: &[u8]) -> Result<Vec<u8>> {
    unsafe {
        let input = wic.CreateStream()?;
        input.InitializeFromMemory(bytes)?;
        let frame = wic.CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        crate::draw::reasonable(&frame)?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&converter, POSTER.0, POSTER.1, WICBitmapInterpolationModeFant)?;
        let mut pixels = vec![0u8; (POSTER.0 * POSTER.1 * 4) as usize];
        scaler.CopyPixels(std::ptr::null(), POSTER.0 * 4, &mut pixels)?;
        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_sealed() {
        let key = "0123456789abcdef0123456789abcdef";
        let sealed = seal(key).unwrap();
        assert!(!sealed.contains(key));
        assert_eq!(unseal(&sealed).as_deref(), Some(key));
        assert_eq!(unseal("zz"), None);
        assert_eq!(unseal("00ff"), None);
        assert!(key_looks_right(key) && !key_looks_right("short") && !key_looks_right("0123456789abcdef\r\nX: y"));
    }

    #[test]
    fn public_servers_require_https_before_reading_the_key() {
        assert_eq!(server_url("tv.example.com").unwrap().text(), "https://tv.example.com");
        assert_eq!(server_url("tv.example.com:8989/base").unwrap().text(), "https://tv.example.com:8989/base");
        assert_eq!(server_url("nas:7878").unwrap().text(), "http://nas:7878");
        assert_eq!(server_url("http://box.tail.ts.net").unwrap().text(), "http://box.tail.ts.net");
        let saved = Server { address: "http://tv.example.com".into(), ..Default::default() };
        assert!(call(MOVIES, &saved, w!("GET"), "", None).unwrap_err().contains("https://"));
    }

    #[test]
    fn folders_are_single_lines() {
        let folders = root_folders(r#"[{"path":"/shows"},{"path":"/a\nradarr=http://other"},{"path":"a\rb"}]"#).unwrap();
        assert_eq!(folders, ["/shows"]);
    }

    #[test]
    fn slow_polls_do_not_pile_up() {
        let (send, receive) = channel();
        let mut l = Library { looks: Some(send), ..Default::default() };
        for _ in 0..10 {
            l.ask(Look::History);
            l.ask(Look::Queue);
        }
        assert_eq!(receive.try_iter().count(), 2);
    }

    #[test]
    fn queue_labels_have_a_display_limit() {
        let long = "é".repeat(10_000);
        let d = read_queue(&format!(r#"[{{"title":"{long}","status":"failed","errorMessage":"{long}"}}]"#)).unwrap();
        assert_eq!((d[0].title.chars().count(), d[0].state.chars().count()), (512, 512));
    }

    #[test]
    fn downloads_are_read() {
        let d = read_queue(
            r#"{"page":1,"records":[
            {"id":1,"movieId":5,"movie":{"title":"One","year":2020},"title":"One.2020.rel","size":1000,"sizeleft":250,"timeleft":"00:12:34","status":"downloading","trackedDownloadStatus":"ok","trackedDownloadState":"downloading","downloadId":"A"},
            {"id":2,"series":{"title":"Two"},"episode":{"seasonNumber":2,"episodeNumber":5},"size":0,"sizeleft":0,"status":"completed","trackedDownloadStatus":"warning","trackedDownloadState":"importBlocked","statusMessages":[{"title":"x","messages":["No files found"]}],"downloadId":"B"},
            {"id":3,"series":{"title":"Three"},"episode":{"seasonNumber":1,"episodeNumber":1},"size":10,"sizeleft":5,"status":"paused","downloadId":"C"},
            {"id":4,"series":{"title":"Three"},"episode":{"seasonNumber":1,"episodeNumber":2},"size":10,"sizeleft":5,"status":"paused","downloadId":"C"},
            {"id":5,"title":"unknown.thing","status":"queued","timeleft":null}]}"#,
        )
        .unwrap();
        assert_eq!(d.len(), 4);
        assert_eq!((d[0].title.as_str(), d[0].detail.as_str(), d[0].done, d[0].state.as_str(), d[0].stuck), ("One", "2020", 0.75, "12 min", false));
        assert_eq!((d[1].detail.as_str(), d[1].state.as_str(), d[1].stuck), ("S02E05", "No files found", true));
        assert_eq!((d[2].detail.as_str(), d[2].state.as_str()), ("Season 1  ·  2 episodes", "Paused"));
        assert_eq!((d[3].title.as_str(), d[3].state.as_str()), ("unknown.thing", "Waiting its turn"));
        assert!(read_queue("<html>").is_err());
    }

    #[test]
    fn time_left_reads_naturally() {
        for (text, out) in [("00:00:20", "Under a minute"), ("00:05:00", "5 min"), ("02:03:04", "2 h 3 min"), ("1.02:03:04", "1 d 2 h"), ("", ""), ("00:01:02.5000000", "1 min")] {
            assert_eq!(remaining(text), out, "{text}");
        }
    }

    #[test]
    fn coming_up_skips_the_past_and_names_days() {
        let today = day_number(2027, 1, 1);
        assert_eq!(today, 20819);
        let t = |s| read_time(s).unwrap();
        assert_eq!(when(&t("2027-01-01T21:00:00Z"), today, true), "Today 21:00");
        assert_eq!(when(&t("2027-01-02"), today, false), "Tomorrow");
        assert_eq!(when(&t("2027-01-04T18:05:00Z"), today, true), "Mon 18:05");
        assert_eq!(when(&t("2027-01-15"), today, false), "Fri 15 Jan");
        let m = read_coming(
            MOVIES,
            r#"[{"title":"A","inCinemas":"2026-10-01T00:00:00Z","digitalRelease":"2027-01-03T00:00:00Z","physicalRelease":"2027-02-01T00:00:00Z"},
                {"title":"B","inCinemas":"2026-10-01T00:00:00Z"},{"title":"C","digitalRelease":"2027-01-02T00:00:00Z","hasFile":true}]"#,
            today,
        )
        .unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].when.as_str(), m[0].detail.as_str()), ("Sun", "Digital"));
        let s = read_coming(SHOWS, r#"[{"airDateUtc":"2027-01-10T12:00:00Z","seasonNumber":1,"episodeNumber":9,"series":{"title":"S"}},{"airDateUtc":"2026-12-25T12:00:00Z","series":{"title":"Old"}}]"#, today).unwrap();
        assert_eq!((s.len(), s[0].detail.as_str()), (1, "S01E09"));
    }

    #[test]
    fn finished_downloads_are_announced_once_and_together() {
        let h = read_history(
            r#"{"records":[{"id":9,"eventType":"downloadFolderImported","series":{"title":"S"},"episode":{"seasonNumber":1,"episodeNumber":2}},{"id":8,"eventType":"grabbed"},
            {"id":7,"eventType":"downloadFolderImported","movie":{"title":"M"}}]}"#,
        )
        .unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(announce(&h[..1]).unwrap(), "S S01E02 is ready");
        assert_eq!(announce(&h[1..]).unwrap(), "M is ready");
        assert_eq!(announce(&h).unwrap(), "2 downloads are ready");
        assert_eq!(announce(&[h[0].clone(), h[0].clone()]).unwrap(), "S: 2 new episodes");
        assert_eq!(announce(&[]), None);
    }

    #[test]
    fn requests_carry_the_chosen_settings() {
        let choices = Choices { version: "4.0.1".into(), qualities: vec![(1, "Any".into()), (4, "HD-1080p".into()), (6, "Ultra".into())], folders: vec!["/tv".into(), "/anime".into()] };
        let found = read_found(SHOWS, r#"[{"title":"S","year":2020,"tvdbId":123,"seasons":[{"seasonNumber":1}],"images":[{"coverType":"poster","remoteUrl":"https://artworks.thetvdb.com/x.jpg"}]},{"title":"Mine","id":4}]"#).unwrap();
        assert!(!found[0].owned && found[1].owned);
        assert_eq!(found[0].poster, "https://artworks.thetvdb.com/x.jpg");
        let sent = |server: &Server, which, c: &Choices| JsonObject::Parse(&HSTRING::from(order(which, server, c, &found[0].body, "firstSeason").unwrap())).unwrap();
        let o = sent(&Server::default(), SHOWS, &choices);
        assert_eq!((number(&o, "qualityProfileId"), string(&o, "rootFolderPath"), number(&o, "tvdbId")), (4.0, "/tv".into(), 123.0));
        let options = inside(&o, "addOptions").unwrap();
        assert!(yes(&options, "searchForMissingEpisodes") && string(&options, "monitor") == "firstSeason");
        assert!(o.GetNamedNumber(h!("languageProfileId")).is_err());
        let o = sent(&Server { quality: 6, folder: "/anime".into(), ..Default::default() }, MOVIES, &choices);
        assert_eq!((number(&o, "qualityProfileId"), string(&o, "rootFolderPath")), (6.0, "/anime".into()));
        assert!(yes(&inside(&o, "addOptions").unwrap(), "searchForMovie"));
        assert!(order(SHOWS, &Server::default(), &Choices::default(), "{}", "all").is_err());
    }

    #[test]
    fn results_take_turns_and_exact_names_win() {
        let f = |which, title: &str| Found2 { which, title: title.into(), year: 0, owned: false, poster: String::new(), body: String::new() };
        let out = mixed("dark", vec![f(0, "Dark City"), f(0, "Darkness")], vec![f(1, "Darker"), f(1, "Dark")]);
        assert_eq!(out.iter().map(|f| f.title.as_str()).collect::<Vec<_>>(), ["Dark", "Dark City", "Darker", "Darkness"]);
    }

    /// Needs test servers: RADARR and SONARR hold their addresses and KEY their key.
    /// It requests the first result, so never point this at real ones.
    #[test]
    #[ignore]
    fn live_servers() {
        let var = |n: &str| std::env::var(n).unwrap();
        let server = |n: &str, key: &str| Server { address: var(n), sealed: seal(key).unwrap(), ..Default::default() };
        let servers = [server("RADARR", &var("KEY")), server("SONARR", &var("KEY"))];
        assert_eq!(check(MOVIES, &server("RADARR", "ffffffffffffffffffffffffffffffff")).unwrap_err(), "The key was not accepted");
        assert_eq!(check(MOVIES, &servers[SHOWS]).unwrap_err(), "That is Sonarr, not Radarr");
        assert_eq!(check(MOVIES, &Server { address: "http://127.0.0.1:9".into(), ..servers[0].clone() }).unwrap_err(), "Could not be reached");
        for (i, s) in servers.iter().enumerate() {
            let c = check(i, s).unwrap();
            println!("{} {}: {:?}, {:?}", NAMES[i], c.version, c.quality(0), c.folders);
            println!("  queue {:?}", queue(i, s).unwrap());
            println!("  coming {:?}", coming(i, s).unwrap());
            println!("  ready {:?}", history(i, s).unwrap());
        }
        let (found, trouble) = search("inception", &servers);
        assert_eq!(trouble, None);
        println!("found {:?}", found.iter().map(|f| (f.which, &f.title, f.owned)).collect::<Vec<_>>());
        for f in found.iter().filter(|f| !f.owned) {
            println!("request {}: {:?}", f.title, add(f.which, &servers[f.which], &f.body, "all"));
        }
        posters_for(found.iter().map(|f| f.poster.clone()).collect(), |i, p| {
            println!("poster {i}: {:?} bytes", p.map(|p| p.len()));
            true
        });
    }

    #[test]
    fn posters_come_from_known_places_only() {
        assert_eq!(poster_url("https://image.tmdb.org/t/p/original/a.jpg").unwrap().path, "/t/p/w185/a.jpg");
        assert!(poster_url("https://artworks.thetvdb.com/banners/a.jpg").is_some());
        for bad in ["http://image.tmdb.org/a.jpg", "https://evil.example/a.jpg", "", "/MediaCover/1/poster.jpg"] {
            assert!(poster_url(bad).is_none(), "{bad}");
        }
    }
}
