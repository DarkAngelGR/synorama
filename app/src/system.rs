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
    art_for: String,
}

impl Media {
    pub fn new() -> Media {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|a| a.get()).ok();
        Media { manager, ..Default::default() }
    }

    pub fn has_song(&self) -> bool {
        !self.title.is_empty()
    }

    pub fn refresh(&mut self, f: &Factories) {
        if self.read(f).is_err() {
            self.session = None;
            self.title.clear();
            self.artist.clear();
            self.playing = false;
            self.art = None;
            self.art_for.clear();
        }
    }

    fn read(&mut self, f: &Factories) -> Result<()> {
        let manager = self.manager.as_ref().ok_or_else(Error::empty)?;
        let session = manager.GetCurrentSession()?;
        let p = session.TryGetMediaPropertiesAsync()?.get()?;
        self.title = p.Title()?.to_string();
        self.artist = p.Artist()?.to_string();
        self.playing = session.GetPlaybackInfo()?.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        self.session = Some(session);
        let key = format!("{}|{}", self.title, self.artist);
        if key != self.art_for {
            // Art can arrive a moment after the title, so only remember success.
            self.art = p.Thumbnail().and_then(|t| decode(f, &t.OpenReadAsync()?.get()?)).ok();
            if self.art.is_some() {
                self.art_for = key;
            }
        }
        Ok(())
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
