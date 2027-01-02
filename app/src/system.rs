//! What Synorama reads from Windows: volume, CPU, memory, the current song, full screen.
use crate::draw::Factories;
use std::cell::RefCell;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ART: u32 = 96;
const BLUR: u32 = 5;

thread_local! {
    static ENDPOINT: RefCell<Option<(IAudioEndpointVolume, Instant)>> = const { RefCell::new(None) };
}

/// The speaker volume control, looked up again every couple of seconds in case the device changed.
fn endpoint() -> Result<IAudioEndpointVolume> {
    ENDPOINT.with_borrow_mut(|cached| {
        if let Some((e, at)) = cached {
            if at.elapsed() < Duration::from_secs(2) {
                return Ok(e.clone());
            }
        }
        let e: IAudioEndpointVolume = unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)?
        };
        *cached = Some((e.clone(), Instant::now()));
        Ok(e)
    })
}

/// (level 0..1, muted)
pub fn volume() -> (f32, bool) {
    let read = || -> Result<(f32, bool)> {
        let e = endpoint()?;
        unsafe { Ok((e.GetMasterVolumeLevelScalar()?, e.GetMute()?.as_bool())) }
    };
    read().unwrap_or((0.0, false))
}

pub fn set_volume(level: f32) {
    if let Ok(e) = endpoint() {
        unsafe {
            let _ = e.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
        }
    }
}

pub fn toggle_mute() {
    if let Ok(e) = endpoint() {
        unsafe {
            if let Ok(m) = e.GetMute() {
                let _ = e.SetMute(!m.as_bool(), std::ptr::null());
            }
        }
    }
}

#[derive(Default)]
pub struct Stats {
    idle: u64,
    total: u64,
    pub cpu: u32,
    pub memory: u32,
    pub used_gb: f32,
}

impl Stats {
    pub fn refresh(&mut self) {
        let as_u64 = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        unsafe {
            let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).is_ok() {
                let (idle, total) = (as_u64(i), as_u64(k) + as_u64(u));
                let (di, dt) = (idle - self.idle, total - self.total);
                // The first reading only sets the starting point.
                if self.total != 0 && dt > 0 {
                    self.cpu = (100.0 * (dt.saturating_sub(di)) as f64 / dt as f64).round() as u32;
                }
                self.idle = idle;
                self.total = total;
            }
            let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut m).is_ok() {
                self.memory = m.dwMemoryLoad;
                self.used_gb = (m.ullTotalPhys - m.ullAvailPhys) as f32 / 1_073_741_824.0;
            }
        }
    }
}

// ---------- the current song, read on its own thread so a slow player cannot stall the interface ----------

enum Command {
    Previous,
    Toggle,
    Next,
    Seek(f64),
    /// Windows says something about the song changed.
    Look,
    /// Another player took over.
    Switched,
}

#[derive(Default, Clone)]
struct Snapshot {
    version: u64,
    title: String,
    artist: String,
    playing: bool,
    length: f64,
    position: f64,
    read_at: Option<Instant>,
    /// Counts up whenever the picture changes.
    art_version: u64,
    art: Option<Arc<Vec<u8>>>,
    blur: Option<Arc<Vec<u8>>>,
    accent: Option<u32>,
}

pub struct Media {
    shared: Arc<Mutex<Snapshot>>,
    commands: Sender<Command>,
    seen: Snapshot,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub length: f64,
    pub art: Option<IWICBitmapSource>,
    /// The art shrunk to a few pixels; stretched back up it reads as a blur.
    pub blur: Option<IWICBitmapSource>,
    /// The colour the user chose, instead of the one from the cover.
    pub chosen: Option<u32>,
    /// The theme's colour was chosen, so the cover keeps to its own place.
    pub themed: bool,
}

impl Media {
    /// `tell` is called from another thread whenever there is something new to pick up.
    pub fn new(tell: impl Fn() + Send + 'static) -> Media {
        let shared = Arc::new(Mutex::new(Snapshot::default()));
        let (commands, inbox) = channel::<Command>();
        let (output, news) = (shared.clone(), commands.clone());
        std::thread::spawn(move || {
            unsafe {
                if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                    return;
                }
            }
            let Ok(wic) = (unsafe { CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }) else { return };
            let mut reader = Reader { wic, manager: None, art_for: String::new(), state: Snapshot::default(), news, watched: None, tries: 0 };
            loop {
                // Windows announces changes. The slow look is only in case one is missed,
                // and the quick one for cover art that arrives a little after the title.
                let wait = if reader.art_is_late() { 1 } else { 10 };
                let mut next = match inbox.recv_timeout(Duration::from_secs(wait)) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => None,
                };
                // Changes come in bursts; one look covers them all.
                let mut pause = if next.is_some() { 40 } else { 0 };
                while let Some(command) = next {
                    match command {
                        Command::Look => {}
                        Command::Switched => reader.unwatch(),
                        command => {
                            reader.run(command);
                            pause = 200;
                        }
                    }
                    next = inbox.try_recv().ok();
                }
                std::thread::sleep(Duration::from_millis(pause));
                reader.read();
                if let Ok(mut out) = output.lock() {
                    *out = reader.state.clone();
                }
                tell();
            }
        });
        Media {
            shared,
            commands,
            seen: Snapshot::default(),
            title: String::new(),
            artist: String::new(),
            playing: false,
            length: 0.0,
            art: None,
            blur: None,
            chosen: None,
            themed: false,
        }
    }

    /// A song that does not exist, for pictures.
    pub fn sample(f: &Factories) -> Media {
        let art: Vec<u8> = crate::scenes::still(1, ART as i32, ART as i32, &crate::scenes::USUAL).iter().flat_map(|p| (p | 255 << 24).to_le_bytes()).collect();
        let step = ART / BLUR;
        let blur = (0..BLUR * BLUR).flat_map(|i| {
            let at = ((i / BLUR * step * ART + i % BLUR * step) * 4) as usize;
            [art[at], art[at + 1], art[at + 2], 255]
        });
        let (accent, blur) = (accent_of(&art), blur.collect());
        let new = Snapshot { version: 1, art_version: 1, title: "Harbour Lights".into(), artist: "The Night Trains".into(), playing: true, length: 214.0, position: 83.0, art: Some(Arc::new(art)), blur: Some(Arc::new(blur)), accent, ..Default::default() };
        let mut media = Media { shared: Arc::new(Mutex::new(new)), commands: channel().0, seen: Snapshot::default(), title: String::new(), artist: String::new(), playing: false, length: 0.0, art: None, blur: None, chosen: None, themed: false };
        media.refresh(f);
        media
    }

    pub fn has_song(&self) -> bool {
        !self.title.is_empty()
    }

    pub fn accent(&self) -> u32 {
        crate::draw::readable(self.chosen.or(self.seen.accent).unwrap_or(crate::themes::now().accent), crate::draw::light())
    }

    pub fn position(&self) -> f64 {
        let since = match (self.playing, self.seen.read_at) {
            (true, Some(t)) => t.elapsed().as_secs_f64(),
            _ => 0.0,
        };
        (self.seen.position + since).clamp(0.0, self.length.max(0.0))
    }

    /// Picks up the latest reading. Never waits on the music player.
    pub fn refresh(&mut self, f: &Factories) {
        let Ok(new) = self.shared.try_lock().map(|s| s.clone()) else { return };
        if new.version == self.seen.version {
            return;
        }
        if new.art_version != self.seen.art_version {
            let picture = |pixels: &Option<Arc<Vec<u8>>>, side: u32| -> Option<IWICBitmapSource> {
                let pixels = pixels.as_ref()?;
                unsafe { f.wic.CreateBitmapFromMemory(side, side, &GUID_WICPixelFormat32bppPBGRA, side * 4, pixels).ok()?.cast().ok() }
            };
            self.art = picture(&new.art, ART);
            self.blur = picture(&new.blur, BLUR);
        }
        self.title.clone_from(&new.title);
        self.artist.clone_from(&new.artist);
        self.playing = new.playing;
        self.length = new.length;
        self.seen = new;
    }

    pub fn previous(&self) {
        let _ = self.commands.send(Command::Previous);
    }

    pub fn next(&self) {
        let _ = self.commands.send(Command::Next);
    }

    pub fn toggle(&mut self) {
        // Show the change straight away; the next reading confirms it.
        self.seen.position = self.position();
        self.seen.read_at = Some(Instant::now());
        self.playing = !self.playing;
        let _ = self.commands.send(Command::Toggle);
    }

    pub fn seek(&mut self, fraction: f32) {
        if self.length > 0.0 {
            let target = self.length * fraction.clamp(0.0, 1.0) as f64;
            self.seen.position = target;
            self.seen.read_at = Some(Instant::now());
            let _ = self.commands.send(Command::Seek(target));
        }
    }
}

struct Reader {
    wic: IWICImagingFactory,
    manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
    art_for: String,
    state: Snapshot,
    news: Sender<Command>,
    /// The player being listened to, and the numbers needed to stop.
    watched: Option<(GlobalSystemMediaTransportControlsSession, [i64; 3])>,
    /// Looks for the art of this song so far.
    tries: u32,
}

impl Reader {
    fn session(&mut self) -> Result<GlobalSystemMediaTransportControlsSession> {
        if self.manager.is_none() {
            let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
            let news = self.news.clone();
            manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                let _ = news.send(Command::Switched);
                Ok(())
            }))?;
            self.manager = Some(manager);
        }
        let session = self.manager.as_ref().ok_or_else(Error::empty)?.GetCurrentSession()?;
        if self.watched.is_none() {
            let (a, b, c) = (self.news.clone(), self.news.clone(), self.news.clone());
            let tokens = [
                session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = a.send(Command::Look);
                    Ok(())
                }))?,
                session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = b.send(Command::Look);
                    Ok(())
                }))?,
                session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = c.send(Command::Look);
                    Ok(())
                }))?,
            ];
            self.watched = Some((session.clone(), tokens));
        }
        Ok(session)
    }

    fn unwatch(&mut self) {
        if let Some((s, [a, b, c])) = self.watched.take() {
            let _ = (s.RemoveMediaPropertiesChanged(a), s.RemovePlaybackInfoChanged(b), s.RemoveTimelinePropertiesChanged(c));
        }
    }

    fn art_is_late(&self) -> bool {
        !self.state.title.is_empty() && self.tries > 0 && self.tries < 8
    }

    fn run(&mut self, command: Command) {
        let Ok(s) = self.session() else { return };
        let _ = match command {
            Command::Previous => s.TrySkipPreviousAsync().map(drop),
            Command::Toggle => s.TryTogglePlayPauseAsync().map(drop),
            Command::Next => s.TrySkipNextAsync().map(drop),
            Command::Seek(seconds) => s.TryChangePlaybackPositionAsync((seconds * 10_000_000.0) as i64).map(drop),
            Command::Look | Command::Switched => Ok(()),
        };
    }

    fn read(&mut self) {
        self.state.version += 1;
        if self.try_read().is_err() {
            let (version, art_version) = (self.state.version, self.state.art_version + u64::from(self.state.art.is_some()));
            self.state = Snapshot { version, art_version, ..Default::default() };
            self.art_for.clear();
            self.tries = 0;
        }
    }

    fn try_read(&mut self) -> Result<()> {
        let session = self.session()?;
        let p = session.TryGetMediaPropertiesAsync()?.get()?;
        let (title, artist) = (p.Title()?.to_string(), p.Artist()?.to_string());
        if (&title, &artist) != (&self.state.title, &self.state.artist) {
            self.tries = 0;
        }
        (self.state.title, self.state.artist) = (title, artist);
        self.state.playing = session.GetPlaybackInfo()?.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        self.timeline(&session);
        let key = format!("{}|{}", self.state.title, self.state.artist);
        if key != self.art_for {
            // Art can arrive a moment after the title, so only remember success.
            let decoded = p.Thumbnail().and_then(|t| decode(&self.wic, &t.OpenReadAsync()?.get()?)).ok();
            let had = self.state.art.is_some();
            self.tries += 1;
            match decoded {
                Some((art, blur)) => {
                    self.state.accent = accent_of(&art);
                    self.state.art = Some(Arc::new(art));
                    self.state.blur = Some(Arc::new(blur));
                    self.state.art_version += 1;
                    self.art_for = key;
                    self.tries = 0;
                }
                None if had => {
                    (self.state.art, self.state.blur, self.state.accent) = (None, None, None);
                    self.state.art_version += 1;
                }
                None => {}
            }
        }
        Ok(())
    }

    fn timeline(&mut self, session: &GlobalSystemMediaTransportControlsSession) {
        self.state.length = 0.0;
        let Ok(t) = session.GetTimelineProperties() else { return };
        let (Ok(at), Ok(end), Ok(updated)) = (t.Position(), t.EndTime(), t.LastUpdatedTime()) else { return };
        let seconds = |ticks: i64| ticks as f64 / 10_000_000.0;
        let mut position = seconds(at.Duration);
        // Players report the position only now and then; add the time since.
        if self.state.playing && updated.UniversalTime > 0 {
            let now = unsafe { GetSystemTimeAsFileTime() };
            let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
            position += seconds((now - updated.UniversalTime).max(0));
        }
        self.state.position = position;
        self.state.length = seconds(end.Duration);
        self.state.read_at = Some(Instant::now());
    }
}

/// Returns the art as raw pixels, full size and tiny.
fn decode(wic: &IWICImagingFactory, stream: &windows::Storage::Streams::IRandomAccessStreamWithContentType) -> Result<(Vec<u8>, Vec<u8>)> {
    let size = stream.Size()? as u32;
    if size == 0 || size > 20_000_000 {
        return Err(Error::empty());
    }
    let reader = DataReader::CreateDataReader(stream)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    unsafe {
        let input = wic.CreateStream()?;
        input.InitializeFromMemory(&bytes)?;
        let decoder = wic.CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        crate::draw::reasonable(&frame)?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let shrink = |side: u32| -> Result<Vec<u8>> {
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&converter, side, side, WICBitmapInterpolationModeFant)?;
            let mut pixels = vec![0u8; (side * side * 4) as usize];
            scaler.CopyPixels(std::ptr::null(), side * 4, &mut pixels)?;
            Ok(pixels)
        };
        Ok((shrink(ART)?, shrink(BLUR)?))
    }
}

/// Average of the colourful pixels, brightened so it reads on a dark card.
fn accent_of(pixels: &[u8]) -> Option<u32> {
    let (mut sum, mut total) = ([0f32; 3], 0f32);
    for p in pixels.chunks_exact(4) {
        let (b, g, r) = (p[0] as f32, p[1] as f32, p[2] as f32);
        let colourful = (r.max(g).max(b) - r.min(g).min(b)) / 255.0;
        let weight = colourful * colourful + 0.002;
        sum[0] += r * weight;
        sum[1] += g * weight;
        sum[2] += b * weight;
        total += weight;
    }
    if total == 0.0 {
        return None;
    }
    let [r, g, b] = sum.map(|v| v / total);
    let lift = 235.0 / r.max(g).max(b).max(1.0);
    // Mix in some white so dark or very pure colours stay legible.
    let [r, g, b] = [r, g, b].map(|v| ((v * lift) * 0.82 + 255.0 * 0.18).min(255.0) as u32);
    Some((r << 16) | (g << 8) | b)
}

// ---------- what is on screen ----------

pub fn class_of(h: HWND) -> String {
    let mut name = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut name) };
    String::from_utf16_lossy(&name[..n.max(0) as usize])
}

fn title_of(h: HWND) -> String {
    let mut name = [0u16; 96];
    let n = unsafe { GetWindowTextW(h, &mut name) };
    String::from_utf16_lossy(&name[..n.max(0) as usize])
}

/// Recognised by window name only: Synorama never opens or touches a game's process.
pub fn is_game(h: HWND) -> bool {
    match class_of(h).as_str() {
        "UnrealWindow" => title_of(h).trim() == "VALORANT",
        "RiotWindowClass" => title_of(h).starts_with("League of Legends (TM)"),
        _ => false,
    }
}

fn on_primary(h: HWND) -> Option<RECT> {
    unsafe {
        let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        // 1 = MONITORINFOF_PRIMARY
        (GetMonitorInfoW(monitor, &mut info).as_bool() && info.dwFlags & 1 != 0).then_some(info.rcMonitor)
    }
}

unsafe extern "system" fn find_maximized(h: HWND, found: LPARAM) -> BOOL {
    if IsWindowVisible(h).as_bool() && IsZoomed(h).as_bool() && !IsIconic(h).as_bool() && on_primary(h).is_some() {
        // Windows on other virtual desktops are "cloaked".
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        if cloaked == 0 {
            *(found.0 as *mut bool) = true;
            return false.into();
        }
    }
    true.into()
}

/// (a game or video covers the screen, the desktop is hidden behind windows)
pub fn screen_state() -> (bool, bool) {
    unsafe {
        let exclusive = matches!(SHQueryUserNotificationState(), Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE);
        let h = GetForegroundWindow();
        let mut full = exclusive;
        if !h.is_invalid() && !matches!(class_of(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            if is_game(h) {
                full = true;
            } else if let Some(m) = on_primary(h) {
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                full |= r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
            }
        }
        if full {
            return (true, true);
        }
        let mut covered = false;
        let _ = EnumWindows(Some(find_maximized), LPARAM(&mut covered as *mut bool as isize));
        (false, covered)
    }
}

/// The look chosen in Windows' own settings.
/// What Windows' settings say: for apps, or for the taskbar.
pub fn windows_is_light(taskbar: bool) -> bool {
    use windows::Win32::System::Registry::*;
    let (mut value, mut size) = (0u32, 4u32);
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key, if taskbar { w!("SystemUsesLightTheme") } else { w!("AppsUseLightTheme") }, RRF_RT_REG_DWORD, None, Some((&mut value as *mut u32).cast()), Some(&mut size)).is_ok() && value == 1 }
}
