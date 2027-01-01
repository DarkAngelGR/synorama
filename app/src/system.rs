//! What Notch reads from Windows: volume, CPU, memory, the current song, full screen.
use crate::draw::Factories;
use windows::core::*;
use windows::Media::Control::*;
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn endpoint() -> Result<IAudioEndpointVolume> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)
    }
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
    pub total_gb: f32,
}

impl Stats {
    pub fn refresh(&mut self) {
        let as_u64 = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        unsafe {
            let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).is_ok() {
                let (idle, total) = (as_u64(i), as_u64(k) + as_u64(u));
                let (di, dt) = (idle - self.idle, total - self.total);
                if dt > 0 {
                    self.cpu = (100.0 * (dt.saturating_sub(di)) as f64 / dt as f64).round() as u32;
                }
                self.idle = idle;
                self.total = total;
            }
            let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut m).is_ok() {
                self.memory = m.dwMemoryLoad;
                self.total_gb = m.ullTotalPhys as f32 / 1_073_741_824.0;
                self.used_gb = (m.ullTotalPhys - m.ullAvailPhys) as f32 / 1_073_741_824.0;
            }
        }
    }
}

#[derive(Default)]
pub struct Media {
    manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
    session: Option<GlobalSystemMediaTransportControlsSession>,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub art: Option<IWICBitmapSource>,
    /// The art shrunk to a few pixels; stretched back up it reads as a blur.
    pub blur: Option<IWICBitmapSource>,
    art_for: String,
    /// A bright colour taken from the album art.
    accent: Option<u32>,
    /// Song position and length in seconds; zero length when the player does not say.
    position: f64,
    pub length: f64,
    read_at: Option<std::time::Instant>,
}

impl Media {
    pub fn new() -> Media {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|a| a.get()).ok();
        Media { manager, ..Default::default() }
    }

    pub fn has_song(&self) -> bool {
        !self.title.is_empty()
    }

    pub fn accent(&self) -> u32 {
        self.accent.unwrap_or(0x0a84ff)
    }

    pub fn position(&self) -> f64 {
        let since = match (self.playing, self.read_at) {
            (true, Some(t)) => t.elapsed().as_secs_f64(),
            _ => 0.0,
        };
        (self.position + since).clamp(0.0, self.length.max(0.0))
    }

    pub fn refresh(&mut self, f: &Factories) {
        if self.read(f).is_err() {
            self.session = None;
            self.title.clear();
            self.artist.clear();
            self.playing = false;
            self.art = None;
            self.blur = None;
            self.art_for.clear();
            self.accent = None;
            self.length = 0.0;
        }
    }

    fn read(&mut self, f: &Factories) -> Result<()> {
        let manager = self.manager.as_ref().ok_or_else(Error::empty)?;
        let session = manager.GetCurrentSession()?;
        let p = session.TryGetMediaPropertiesAsync()?.get()?;
        self.title = p.Title()?.to_string();
        self.artist = p.Artist()?.to_string();
        self.playing = session.GetPlaybackInfo()?.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        self.read_timeline(&session);
        self.session = Some(session);
        let key = format!("{}|{}", self.title, self.artist);
        if key != self.art_for {
            // Art can arrive a moment after the title, so only remember success.
            self.art = p.Thumbnail().and_then(|t| decode(f, &t.OpenReadAsync()?.get()?)).ok();
            self.accent = self.art.as_ref().and_then(accent_of);
            self.blur = self.art.as_ref().and_then(|a| shrink(f, a, 5).ok());
            if self.art.is_some() {
                self.art_for = key;
            }
        }
        Ok(())
    }

    fn read_timeline(&mut self, session: &GlobalSystemMediaTransportControlsSession) {
        self.length = 0.0;
        let Ok(t) = session.GetTimelineProperties() else { return };
        let (Ok(at), Ok(end), Ok(updated)) = (t.Position(), t.EndTime(), t.LastUpdatedTime()) else { return };
        let seconds = |ticks: i64| ticks as f64 / 10_000_000.0;
        let mut position = seconds(at.Duration);
        // Players report the position only now and then; add the time since.
        if self.playing && updated.UniversalTime > 0 {
            let now = unsafe { GetSystemTimeAsFileTime() };
            let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
            position += seconds((now - updated.UniversalTime).max(0));
        }
        self.position = position;
        self.length = seconds(end.Duration);
        self.read_at = Some(std::time::Instant::now());
    }

    pub fn previous(&self) {
        if let Some(s) = &self.session {
            let _ = s.TrySkipPreviousAsync();
        }
    }
    pub fn toggle(&self) {
        if let Some(s) = &self.session {
            let _ = s.TryTogglePlayPauseAsync();
        }
    }
    pub fn next(&self) {
        if let Some(s) = &self.session {
            let _ = s.TrySkipNextAsync();
        }
    }
}

fn decode(f: &Factories, stream: &windows::Storage::Streams::IRandomAccessStreamWithContentType) -> Result<IWICBitmapSource> {
    let size = stream.Size()? as u32;
    if size == 0 || size > 20_000_000 {
        return Err(Error::empty());
    }
    let reader = DataReader::CreateDataReader(stream)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    unsafe {
        let input = f.wic.CreateStream()?;
        input.InitializeFromMemory(&bytes)?;
        let decoder = f.wic.CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let scaler = f.wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, 96, 96, WICBitmapInterpolationModeFant)?;
        let converter = f.wic.CreateFormatConverter()?;
        converter.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        // Copy into memory so it no longer depends on the byte buffer.
        let bitmap = f.wic.CreateBitmapFromSource(&converter, WICBitmapCacheOnLoad)?;
        bitmap.cast()
    }
}

fn shrink(f: &Factories, art: &IWICBitmapSource, side: u32) -> Result<IWICBitmapSource> {
    unsafe {
        let scaler = f.wic.CreateBitmapScaler()?;
        scaler.Initialize(art, side, side, WICBitmapInterpolationModeFant)?;
        f.wic.CreateBitmapFromSource(&scaler, WICBitmapCacheOnLoad)?.cast()
    }
}

/// Average of the colourful pixels, brightened so it reads on a dark card.
fn accent_of(art: &IWICBitmapSource) -> Option<u32> {
    let mut pixels = vec![0u8; 96 * 96 * 4];
    unsafe { art.CopyPixels(std::ptr::null(), 96 * 4, &mut pixels).ok()? };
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
    let [r, g, b] = sum.map(|v| v / total);
    let lift = 235.0 / r.max(g).max(b).max(1.0);
    // Mix in some white so dark or very pure colours stay legible.
    let [r, g, b] = [r, g, b].map(|v| ((v * lift) * 0.82 + 255.0 * 0.18).min(255.0) as u32);
    Some((r << 16) | (g << 8) | b)
}

fn class_of(h: HWND) -> String {
    let mut name = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut name) };
    String::from_utf16_lossy(&name[..n.max(0) as usize])
}

/// (a game or video covers the screen, the desktop is hidden behind a window)
pub fn screen_state() -> (bool, bool) {
    unsafe {
        let exclusive = matches!(SHQueryUserNotificationState(), Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE);
        let h = GetForegroundWindow();
        if h.is_invalid() || matches!(class_of(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return (exclusive, exclusive);
        }
        let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        // MONITORINFOF_PRIMARY
        if !GetMonitorInfoW(monitor, &mut info).as_bool() || info.dwFlags & 1 == 0 {
            return (exclusive, exclusive);
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let m = info.rcMonitor;
        let full = exclusive || (r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom);
        (full, full || IsZoomed(h).as_bool())
    }
}
