//! Live wallpaper: a window placed behind the desktop icons.
use crate::config;
use crate::draw::*;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

pub const NAMES: [&str; 5] = ["Off", "Waves", "Aurora", "Starfield", "My video"];

/// Set when a video cannot be played, so the app can say so.
pub static VIDEO_FAILED: AtomicBool = AtomicBool::new(false);

#[implement(IMFMediaEngineNotify)]
struct Notify;

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            config::log(&format!("video error {param1} {param2:#x}"));
            VIDEO_FAILED.store(true, Ordering::Relaxed);
        }
        Ok(())
    }
}

enum Content {
    /// Has its own drawing library, so the graphics device goes away together with the wallpaper.
    Scene { target: ID2D1HwndRenderTarget, tools: Box<Factories>, kind: u32, time: f32 },
    Video(IMFMediaEngine),
}

pub struct Wallpaper {
    pub hwnd: HWND,
    content: Content,
    paused: bool,
}

/// Creates a child of the desktop that sits under the icons.
fn desktop_window(width: i32, height: i32) -> Result<HWND> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None)?;
        // Asks Explorer to prepare the wallpaper layer.
        SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None);

        // Windows 11 24H2 and later: icons and wallpaper layers are children of Progman.
        let icons_in_progman = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).ok();
        let parent = match icons_in_progman {
            Some(_) => progman,
            None => {
                // Older layout: the WorkerW that follows the one holding the icons.
                let mut after = HWND::default();
                let mut found = progman;
                while let Ok(worker) = FindWindowExW(None, Some(after), w!("WorkerW"), None) {
                    if FindWindowExW(Some(worker), None, w!("SHELLDLL_DefView"), None).is_ok() {
                        if let Ok(next) = FindWindowExW(None, Some(worker), w!("WorkerW"), None) {
                            found = next;
                        }
                        break;
                    }
                    after = worker;
                }
                found
            }
        };
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE,
            w!("NotchWallpaper"),
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_DISABLED,
            0,
            0,
            width,
            height,
            Some(parent),
            None,
            None,
            None,
        )?;
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
        if let Some(icons) = icons_in_progman {
            SetWindowPos(hwnd, Some(icons), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)?;
        }
        Ok(hwnd)
    }
}

impl Wallpaper {
    pub fn new(choice: u32, video: &str, width: i32, height: i32) -> Result<Wallpaper> {
        let hwnd = desktop_window(width, height)?;
        let content = Self::content(hwnd, choice, video, width, height);
        match content {
            Ok(content) => Ok(Wallpaper { hwnd, content, paused: false }),
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                Err(e)
            }
        }
    }

    fn content(hwnd: HWND, choice: u32, video: &str, width: i32, height: i32) -> Result<Content> {
        unsafe {
            if choice == 4 {
                if !std::path::Path::new(video).is_file() {
                    return Err(Error::empty());
                }
                // Loaded only for people who use a video.
                static VIDEO_PARTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                if !*VIDEO_PARTS.get_or_init(|| MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok()) {
                    return Err(Error::from(E_FAIL));
                }
                let mut attributes = None;
                MFCreateAttributes(&mut attributes, 3)?;
                let attributes = attributes.ok_or_else(Error::empty)?;
                let notify: IMFMediaEngineNotify = Notify.into();
                attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
                attributes.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, hwnd.0 as u64)?;
                let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                // Keep few frames waiting, and do not decode sound that is never played.
                let lean = (MF_MEDIA_ENGINE_REAL_TIME_MODE.0 | MF_MEDIA_ENGINE_FORCEMUTE.0) as u32;
                let engine = factory.CreateInstance(lean, &attributes)?;
                engine.SetMuted(true)?;
                engine.SetLoop(true)?;
                engine.SetAutoPlay(true)?;
                engine.SetSource(&BSTR::from(video))?;
                return Ok(Content::Video(engine));
            }
            let properties = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U { width: width as u32, height: height as u32 },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let base = D2D1_RENDER_TARGET_PROPERTIES { dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let tools = Box::new(Factories::new()?);
            let target = tools.d2d.CreateHwndRenderTarget(&base, &properties)?;
            Ok(Content::Scene { target, tools, kind: choice, time: 0.0 })
        }
    }

    /// True for the built-in scenes, which need a frame timer.
    pub fn animated(&self) -> bool {
        matches!(self.content, Content::Scene { .. }) && !self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        // Checked every time: a video that was still loading may have started since.
        if let Content::Video(engine) = &self.content {
            unsafe {
                let stopped = engine.IsPaused().as_bool();
                if paused && !stopped {
                    let _ = engine.Pause();
                } else if !paused && stopped {
                    let _ = engine.Play();
                }
            }
        }
    }

    /// Draws the next frame of a built-in scene. Videos draw themselves.
    /// Returns false when the graphics device was lost and the wallpaper must be rebuilt.
    pub fn frame(&mut self, seconds: f32) -> bool {
        if let Content::Scene { target, tools, kind, time } = &mut self.content {
            *time += seconds;
            unsafe {
                let Ok(rt) = target.cast::<ID2D1RenderTarget>() else { return true };
                let size = rt.GetSize();
                rt.BeginDraw();
                let painter = Painter { rt: rt.clone(), f: tools, opacity: 1.0.into() };
                match kind {
                    1 => waves(&painter, size.width, size.height, *time),
                    2 => aurora(&painter, size.width, size.height, *time),
                    _ => starfield(&painter, size.width, size.height, *time),
                }
                if let Err(e) = rt.EndDraw(None, None) {
                    return e.code() != D2DERR_RECREATE_TARGET;
                }
            }
        }
        true
    }
}

impl Drop for Wallpaper {
    fn drop(&mut self) {
        unsafe {
            if let Content::Video(engine) = &self.content {
                let _ = engine.Shutdown();
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn background(p: &Painter, w: f32, h: f32, top: u32, bottom: u32) {
    p.gradient(Rect::new(0.0, 0.0, w, h), 0.0, rgba(top, 1.0), rgba(bottom, 1.0));
}

/// Fills everything below a moving curve.
fn wave(p: &Painter, w: f32, h: f32, base: f32, height: f32, frequency: f32, phase: f32, color: u32, alpha: f32) {
    unsafe {
        let Ok(path) = p.f.d2d.CreatePathGeometry() else { return };
        let Ok(sink) = path.Open() else { return };
        sink.BeginFigure(Vector2 { X: 0.0, Y: h }, D2D1_FIGURE_BEGIN_FILLED);
        for i in 0..=80 {
            let u = i as f32 / 80.0;
            let y = base + height * (u * frequency + phase).sin() + height * 0.35 * (u * frequency * 2.3 - phase * 1.4).sin();
            sink.AddLine(Vector2 { X: u * w, Y: y * h });
        }
        sink.AddLine(Vector2 { X: w, Y: h });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        if sink.Close().is_err() {
            return;
        }
        if let Ok(brush) = p.rt.CreateSolidColorBrush(&rgba(color, alpha), None) {
            p.rt.FillGeometry(&path, &brush, None);
        }
    }
}

fn waves(p: &Painter, w: f32, h: f32, t: f32) {
    background(p, w, h, 0x0a0c20, 0x1c1640);
    wave(p, w, h, 0.46, 0.08, 3.4, t * 0.22, 0x5c3496, 0.9);
    wave(p, w, h, 0.59, 0.07, 4.3, 2.2 - t * 0.28, 0xaa408a, 0.9);
    wave(p, w, h, 0.71, 0.06, 3.8, 4.1 + t * 0.34, 0xd65c5c, 0.9);
    wave(p, w, h, 0.83, 0.05, 5.0, 1.3 - t * 0.40, 0x264a98, 0.95);
}

fn aurora(p: &Painter, w: f32, h: f32, t: f32) {
    background(p, w, h, 0x020611, 0x0b1f2a);
    for (x, y, color) in [(0.24, 0.40, 0x1fd6a0u32), (0.58, 0.52, 0x2aa8d8), (0.82, 0.38, 0x7b5cd6)] {
        let drift = (t * 0.07 + x * 9.0).sin() * 0.06;
        p.glow((x + drift) * w, y * h, h * 0.42, rgba(color, 0.22));
    }
    for (i, color) in [0x1fd6a0u32, 0x2aa8d8, 0x7b5cd6].into_iter().enumerate() {
        let k = i as f32;
        for layer in 0..6 {
            let l = layer as f32;
            let base = 0.34 + k * 0.11 + l * 0.022;
            wave(p, w, h, base, 0.09, 2.6 + k * 0.7, t * (0.12 + k * 0.05) + k * 2.0 + l * 0.08, color, 0.035);
        }
    }
    wave(p, w, h, 0.90, 0.035, 5.5, 1.0, 0x03080c, 1.0);
}

fn starfield(p: &Painter, w: f32, h: f32, t: f32) {
    background(p, w, h, 0x000004, 0x0b0b22);
    // A small fixed pseudo-random sequence keeps each star in its lane.
    let mut seed = 0x2545_f491u32;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed % 10_000) as f32 / 10_000.0
    };
    for _ in 0..260 {
        let (x, y, depth) = (random(), random(), random());
        let sx = (x + t * (0.004 + depth * 0.018)).fract() * w;
        let twinkle = 0.75 + 0.25 * (t * 2.0 + x * 40.0).sin();
        let color = match (y * 977.0) as u32 % 5 {
            0 => 0xffe2c4,
            1 => 0xbfd4ff,
            _ => 0xeef1ff,
        };
        if depth > 0.93 {
            p.glow(sx, y * h, 9.0, rgba(color, 0.30 * twinkle));
        }
        p.circle(sx, y * h, 0.6 + depth * 1.6, rgba(color, (0.25 + depth * 0.75) * twinkle));
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Plays a video behind the desktop icons for some seconds and counts frames.
    /// NOTCH_VIDEO=path cargo test -- --ignored --nocapture live_video
    #[test]
    #[ignore]
    fn live_video_plays_smoothly() {
        unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            DefWindowProcW(h, m, w, l)
        }
        let video = std::env::var("NOTCH_VIDEO").expect("NOTCH_VIDEO");
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain), lpszClassName: w!("NotchWallpaper"), ..Default::default() });
            let w = Wallpaper::new(4, &video, 1920, 1080).unwrap();
            let Content::Video(engine) = &w.content else { panic!("not a video") };
            let extra: IMFMediaEngineEx = engine.cast().unwrap();
            let count = |s| extra.GetStatistics(s).ok().and_then(|v| u32::try_from(&v).ok()).unwrap_or(0);
            // The counters start again on every loop, so add up the steps.
            let (mut shown, mut dropped, mut last, mut longest, mut moved) = (0, 0, (0, 0), 0.0f32, std::time::Instant::now());
            let (began, mut message) = (std::time::Instant::now(), MSG::default());
            while began.elapsed().as_secs() < 12 {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                let now = (count(MF_MEDIA_ENGINE_STATISTIC_FRAMES_RENDERED), count(MF_MEDIA_ENGINE_STATISTIC_FRAMES_DROPPED));
                shown += if now.0 >= last.0 { now.0 - last.0 } else { now.0 };
                dropped += if now.1 >= last.1 { now.1 - last.1 } else { now.1 };
                if now.0 != last.0 {
                    if shown > 10 {
                        longest = longest.max(moved.elapsed().as_secs_f32());
                    }
                    moved = std::time::Instant::now();
                }
                last = now;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            println!("{shown} frames in 12 s, {dropped} dropped, longest wait {longest:.2} s");
            assert!(shown > 300 && dropped * 50 <= shown);
        }
    }
}
