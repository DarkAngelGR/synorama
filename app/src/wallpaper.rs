//! Live wallpaper: a window placed behind the desktop icons.
use crate::config;
use crate::scenes::{self, Palette, Scene};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const NAMES: [&str; 6] = ["Off", "Waves", "Aurora", "Starfield", "My video", "Wallpaper Engine"];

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
    Scene(Scene),
    Video(IMFMediaEngine),
}

pub struct Wallpaper {
    pub hwnd: HWND,
    content: Content,
    paused: bool,
}

/// Windows asks for a repaint when it has wiped the window.
pub extern "system" fn procedure(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            scenes::REDRAW.store(true, Ordering::Relaxed);
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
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
            w!("SynoramaWallpaper"),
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
    pub fn new(choice: u32, video: &str, width: i32, height: i32, palette: &'static Palette) -> Result<Wallpaper> {
        let hwnd = desktop_window(width, height)?;
        let content = Self::content(hwnd, choice, video, width, height, palette);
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

    fn content(hwnd: HWND, choice: u32, video: &str, width: i32, height: i32, palette: &'static Palette) -> Result<Content> {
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
            Ok(Content::Scene(Scene::new(hwnd, choice, width, height, palette)))
        }
    }

    /// True for the built-in scenes, which need a frame timer.
    pub fn animated(&self) -> bool {
        matches!(self.content, Content::Scene(_)) && !self.paused
    }

    pub fn is_video(&self) -> bool {
        matches!(self.content, Content::Video(_))
    }

    /// Milliseconds between frames.
    pub fn interval(&self) -> u32 {
        match &self.content {
            Content::Scene(s) => s.interval(),
            Content::Video(_) => 1000,
        }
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

    /// Other colours for a built-in scene, shown at once even while it stands still.
    pub fn recolour(&mut self, palette: &'static Palette) {
        if let Content::Scene(s) = &mut self.content {
            s.recolour(palette);
            s.frame(0.0);
        }
    }

    /// Draws the next frame of a built-in scene. Videos draw themselves.
    pub fn frame(&mut self, seconds: f32) {
        if let Content::Scene(s) = &mut self.content {
            s.frame(seconds);
        }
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

#[cfg(test)]
mod live {
    use super::*;

    /// Runs each scene at its normal speed in a real window and reports the processor time used.
    /// cargo test --release -- --ignored --nocapture live_scene_cost
    #[test]
    #[ignore]
    fn live_scene_cost() {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let used = || unsafe {
            let mut t = [FILETIME::default(); 4];
            let [a, b, kernel, user] = &mut t;
            GetProcessTimes(GetCurrentProcess(), a, b, kernel, user).unwrap();
            (kernel.dwLowDateTime as f64 + user.dwLowDateTime as f64) / 1e7
        };
        unsafe { RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(procedure), lpszClassName: w!("SynoramaWallpaper"), ..Default::default() }) };
        let look = |hwnd| unsafe {
            use windows::Win32::Graphics::Gdi::*;
            let dc = GetDC(Some(hwnd));
            let seen: Vec<u32> = (0..4000).map(|i| GetPixel(dc, i * 613 % 1920, i * 271 % 1080).0).collect();
            ReleaseDC(Some(hwnd), dc);
            seen
        };
        let cores = std::thread::available_parallelism().unwrap().get() as f64;
        for choice in 1..=3 {
            let mut w = Wallpaper::new(choice, "", 1920, 1080, &scenes::USUAL).unwrap();
            let (wait, began, before, mut frames) = (w.interval(), std::time::Instant::now(), used(), 0);
            while began.elapsed().as_secs() < 8 {
                w.frame(wait as f32 / 1000.0);
                frames += 1;
                let next = std::time::Duration::from_millis((frames * wait) as u64);
                std::thread::sleep(next.saturating_sub(began.elapsed()));
            }
            let cost = used() - before;
            let partial = look(w.hwnd);
            scenes::REDRAW.store(true, Ordering::Relaxed);
            w.frame(0.0);
            assert_eq!(partial, look(w.hwnd), "the window must match a complete redraw");
            println!("{}: {frames} frames, {:.2}% of the processor", NAMES[choice as usize], cost / 8.0 / cores * 100.0);
        }
    }

    /// Plays a video behind the desktop icons for some seconds and counts frames.
    /// SYNORAMA_VIDEO=path cargo test -- --ignored --nocapture live_video
    #[test]
    #[ignore]
    fn live_video_plays_smoothly() {
        unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            DefWindowProcW(h, m, w, l)
        }
        let video = std::env::var("SYNORAMA_VIDEO").expect("SYNORAMA_VIDEO");
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain), lpszClassName: w!("SynoramaWallpaper"), ..Default::default() });
            let w = Wallpaper::new(4, &video, 1920, 1080, &scenes::USUAL).unwrap();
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
