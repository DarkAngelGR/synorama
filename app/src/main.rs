//! Notch: island, desktop widgets and live wallpaper. No network, no admin, no injection.
#![windows_subsystem = "windows"]

mod audio;
mod config;
mod draw;
mod island;
mod system;
mod wallpaper;
mod widgets;

use config::Config;
use draw::{Factories, Surface};
use island::Island;
use std::cell::RefCell;
use system::{Media, Stats};
use wallpaper::Wallpaper;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const WM_NOTES_SAVED: u32 = WM_APP + 2;
const WM_MOUSE_LEFT: u32 = 0x02A3; // WM_MOUSELEAVE

const TICK: usize = 1; // 500 ms: refresh information
const ANIMATE: usize = 2; // island animation
const FRAME: usize = 3; // wallpaper, about 30 frames a second
const CLOSE: usize = 4; // delayed island close
const DANCE: usize = 5; // equalizer bars while music plays

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

struct Widget {
    hwnd: HWND,
    surface: Surface,
}

struct App {
    f: Factories,
    scale: f32,
    screen: (i32, i32),
    config: Config,
    media: Media,
    stats: Stats,
    island: Island,
    island_hwnd: HWND,
    island_surface: Surface,
    widgets: Vec<Widget>,
    wallpaper: Option<Wallpaper>,
    main: HWND,
    notes: String,
    ticks: u32,
    full_screen: bool,
    tracking: bool,
    dragging_volume: bool,
    started: std::time::Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static NOTES_WINDOW: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// Runs `f` on the app unless it is already busy (Windows can call back re-entrantly).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn now() -> SYSTEMTIME {
    unsafe { GetLocalTime() }
}

impl App {
    fn paint_island(&mut self) {
        let time = now();
        let seconds = self.started.elapsed().as_secs_f32();
        let (island, media, stats) = (&self.island, &self.media, &self.stats);
        self.island_surface.paint(&self.f, |p| island.draw(p, media, stats, &time, seconds));
        self.island_surface.present(self.island_hwnd);
    }

    fn paint_widgets(&mut self) {
        let time = now();
        let seconds = self.started.elapsed().as_secs_f32();
        for (kind, w) in self.widgets.iter().enumerate() {
            if self.config.widget_on[kind] {
                let (media, stats, notes) = (&self.media, &self.stats, &self.notes);
                w.surface.paint(&self.f, |p| widgets::draw(p, kind, media, stats, &time, notes, seconds));
                w.surface.present(w.hwnd);
            }
        }
    }

    fn animate(&mut self) {
        unsafe {
            SetTimer(Some(self.main), ANIMATE, 15, None);
        }
    }

    fn tick(&mut self) {
        let (full, covered) = system::screen_state();
        if let Some(w) = &mut self.wallpaper {
            w.set_paused(covered);
        }
        if full != self.full_screen {
            self.full_screen = full;
            unsafe {
                let _ = ShowWindow(self.island_hwnd, if full { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
        }
        // Listen to the speakers only while the bars are on screen.
        audio::listen(!full && self.media.playing);
        // Do nothing else while a game or video covers the screen.
        if full {
            return;
        }
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % 2 == 0 {
            self.media.refresh(&self.f);
            self.stats.refresh();
            self.animate();
            self.paint_island();
            // Only run the fast timer while there is something moving to show.
            unsafe {
                if self.media.playing {
                    SetTimer(Some(self.main), DANCE, 33, None);
                } else {
                    let _ = KillTimer(Some(self.main), DANCE);
                }
            }
            if !covered {
                self.paint_widgets();
            }
        }
        // Explorer may have restarted and taken the wallpaper window with it.
        let lost = self.wallpaper.as_ref().is_some_and(|w| unsafe { !IsWindow(Some(w.hwnd)).as_bool() });
        if lost {
            self.apply_wallpaper();
        }
    }

    fn apply_wallpaper(&mut self) {
        self.wallpaper = None;
        unsafe {
            let _ = KillTimer(Some(self.main), FRAME);
        }
        if self.config.wallpaper != 0 {
            match Wallpaper::new(&self.f, self.config.wallpaper, &self.config.video, self.screen.0, self.screen.1) {
                Ok(mut w) => {
                    w.frame(&self.f, 0.0);
                    self.wallpaper = Some(w);
                    unsafe {
                        SetTimer(Some(self.main), FRAME, 33, None);
                    }
                }
                Err(e) => config::log(&format!("wallpaper failed: {e}")),
            }
        }
        if self.wallpaper.is_none() {
            // Repaint the ordinary wallpaper.
            unsafe {
                let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, None, SPIF_SENDCHANGE);
            }
        }
    }

    fn show_widgets(&mut self) {
        for (kind, w) in self.widgets.iter().enumerate() {
            unsafe {
                let _ = ShowWindow(w.hwnd, if self.config.widget_on[kind] { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
        self.paint_widgets();
    }

    /// Moves a widget to a free space if it would sit on top of another one.
    fn avoid_overlap(&mut self, kind: usize) {
        let px = |v: f32| (v * self.scale).round() as i32;
        let card = |k: usize, (x, y): (i32, i32)| (x, y, x + px(widgets::SIZES[k].0), y + px(widgets::SIZES[k].1));
        let others: Vec<_> = (0..self.widgets.len())
            .filter(|&k| k != kind && self.config.widget_on[k])
            .map(|k| card(k, self.config.widget_pos[k]))
            .collect();
        let free = |pos: (i32, i32)| {
            let a = card(kind, pos);
            a.0 >= 0 && a.1 >= 0 && a.2 <= self.screen.0 && a.3 <= self.screen.1
                && others.iter().all(|b| a.2 <= b.0 || a.0 >= b.2 || a.3 <= b.1 || a.1 >= b.3)
        };
        let now = self.config.widget_pos[kind];
        if free(now) {
            return;
        }
        // Try under and beside the other widgets, nearest to where it was.
        let gap = px(16.0);
        let (w, h) = (px(widgets::SIZES[kind].0), px(widgets::SIZES[kind].1));
        let spot = others
            .iter()
            .flat_map(|b| [(b.0, b.3 + gap), (b.0, b.1 - h - gap), (b.0 - w - gap, b.1), (b.2 + gap, b.1)])
            .filter(|&pos| free(pos))
            .min_by_key(|&(x, y)| (x - now.0).abs() + (y - now.1).abs());
        if let Some(pos) = spot {
            self.config.widget_pos[kind] = pos;
            let margin = px(widgets::MARGIN);
            unsafe {
                let _ = SetWindowPos(self.widgets[kind].hwnd, None, pos.0 - margin, pos.1 - margin, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    fn widget_of(&self, hwnd: HWND) -> Option<usize> {
        self.widgets.iter().position(|w| w.hwnd == hwnd)
    }

    fn set_volume_from(&mut self, x: f32) {
        let bar = island::volume_bar(self.media.has_song());
        system::set_volume((x - bar.x) / bar.w);
        self.paint_island();
    }
}

fn point(lparam: LPARAM, scale: f32) -> (f32, f32) {
    let x = (lparam.0 & 0xffff) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xffff) as i16 as f32;
    (x / scale, y / scale)
}

extern "system" fn island_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            with_app(|a| {
                let (x, y) = point(lparam, a.scale);
                if !a.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    unsafe {
                        a.tracking = TrackMouseEvent(&mut t).is_ok();
                        let _ = KillTimer(Some(a.main), CLOSE);
                    }
                }
                if !a.island.open {
                    a.island.open = true;
                    a.media.refresh(&a.f);
                    a.stats.refresh();
                    a.animate();
                }
                if a.dragging_volume {
                    a.set_volume_from(x);
                }
                let hover = a.island.hit(&a.media, x, y);
                if hover != a.island.hover {
                    a.island.hover = hover;
                    a.paint_island();
                }
            });
        }
        WM_MOUSE_LEFT => {
            with_app(|a| {
                a.tracking = false;
                unsafe {
                    SetTimer(Some(a.main), CLOSE, 350, None);
                }
            });
        }
        WM_LBUTTONDOWN => {
            with_app(|a| {
                let (x, y) = point(lparam, a.scale);
                match a.island.hit(&a.media, x, y) {
                    Some(island::Hit::Previous) => a.media.previous(),
                    Some(island::Hit::Play) => a.media.toggle(),
                    Some(island::Hit::Next) => a.media.next(),
                    Some(island::Hit::Mute) => system::toggle_mute(),
                    Some(island::Hit::Volume) => {
                        a.dragging_volume = true;
                        unsafe {
                            SetCapture(hwnd);
                        }
                        a.set_volume_from(x);
                    }
                    None => {}
                }
                a.paint_island();
            });
        }
        WM_LBUTTONUP => {
            if with_app(|a| std::mem::take(&mut a.dragging_volume)) == Some(true) {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
        }
        WM_MOUSEWHEEL => {
            let up = ((wparam.0 >> 16) & 0xffff) as i16 > 0;
            with_app(|a| {
                system::set_volume(system::volume().0 + if up { 0.02 } else { -0.02 });
                a.paint_island();
            });
        }
        WM_RBUTTONUP => {
            if let Some(main) = with_app(|a| a.main) {
                menu(main);
            }
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

extern "system" fn widget_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        // Keep widgets underneath ordinary windows.
        WM_WINDOWPOSCHANGING => unsafe {
            let pos = &mut *(lparam.0 as *mut WINDOWPOS);
            pos.hwndInsertAfter = HWND_BOTTOM;
            pos.flags &= !SWP_NOZORDER;
        },
        // Everything except buttons drags the widget.
        WM_NCHITTEST => {
            let mut p = POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: ((lparam.0 >> 16) & 0xffff) as i16 as i32 };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut p);
            }
            let button = with_app(|a| a.widget_of(hwnd).and_then(|k| widgets::hit(k, p.x as f32 / a.scale - widgets::MARGIN, p.y as f32 / a.scale - widgets::MARGIN))).flatten();
            return LRESULT(if button.is_some() { HTCLIENT } else { HTCAPTION } as isize);
        }
        WM_EXITSIZEMOVE => {
            with_app(|a| {
                if let Some(k) = a.widget_of(hwnd) {
                    let mut r = RECT::default();
                    unsafe {
                        let _ = GetWindowRect(hwnd, &mut r);
                    }
                    let margin = (widgets::MARGIN * a.scale).round() as i32;
                    a.config.widget_pos[k] = (r.left + margin, r.top + margin);
                    a.config.save();
                }
            });
        }
        WM_LBUTTONDOWN => {
            let hit = with_app(|a| {
                let (x, y) = point(lparam, a.scale);
                let hit = a.widget_of(hwnd).and_then(|k| widgets::hit(k, x - widgets::MARGIN, y - widgets::MARGIN));
                match hit {
                    Some(widgets::Hit::Previous) => a.media.previous(),
                    Some(widgets::Hit::Play) => a.media.toggle(),
                    Some(widgets::Hit::Next) => a.media.next(),
                    _ => {}
                }
                hit
            })
            .flatten();
            if hit == Some(widgets::Hit::Notes) {
                edit_notes();
            }
        }
        WM_NCRBUTTONUP | WM_RBUTTONUP => {
            if let Some(main) = with_app(|a| a.main) {
                menu(main);
            }
        }
        // Stops double-click from maximising a widget.
        WM_NCLBUTTONDBLCLK => {}
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

fn edit_notes() {
    unsafe {
        let open = NOTES_WINDOW.get();
        if open != 0 && IsWindow(Some(HWND(open as _))).as_bool() {
            let _ = SetForegroundWindow(HWND(open as _));
            return;
        }
        let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("NotchNotes"),
            w!("Notch notes (saved when you close this)"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            440,
            360,
            None,
            None,
            None,
            None,
        ) else {
            return;
        };
        let mut r = RECT::default();
        let _ = GetClientRect(window, &mut r);
        let style = WS_CHILD | WS_VISIBLE | WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32);
        let text = HSTRING::from(config::load_notes().replace("\r\n", "\n").replace('\n', "\r\n"));
        if let Ok(edit) = CreateWindowExW(Default::default(), w!("EDIT"), &text, style, 0, 0, r.right, r.bottom, Some(window), None, None, None) {
            let font = CreateFontW(-18, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
            SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            let _ = SetFocus(Some(edit));
        }
        NOTES_WINDOW.set(window.0 as isize);
        let _ = SetForegroundWindow(window);
    }
}

extern "system" fn notes_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE => {
                if let Ok(edit) = GetWindow(hwnd, GW_CHILD) {
                    let (w, h) = ((lparam.0 & 0xffff) as i32, ((lparam.0 >> 16) & 0xffff) as i32);
                    let _ = MoveWindow(edit, 0, 0, w, h, true);
                }
            }
            WM_SETFOCUS => {
                if let Ok(edit) = GetWindow(hwnd, GW_CHILD) {
                    let _ = SetFocus(Some(edit));
                }
            }
            WM_CLOSE => {
                if let Ok(edit) = GetWindow(hwnd, GW_CHILD) {
                    let mut buffer = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
                    let n = GetWindowTextW(edit, &mut buffer) as usize;
                    config::save_notes(&String::from_utf16_lossy(&buffer[..n]).replace("\r\n", "\n"));
                }
                if let Some(main) = with_app(|a| a.main) {
                    let _ = PostMessageW(Some(main), WM_NOTES_SAVED, WPARAM(0), LPARAM(0));
                }
                NOTES_WINDOW.set(0);
                let _ = DestroyWindow(hwnd);
            }
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
    LRESULT(0)
}

fn command_line() -> String {
    std::env::current_exe().map(|p| format!("\"{}\"", p.display())).unwrap_or_default()
}

fn starts_with_windows() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Notch"), RRF_RT_REG_SZ, None, None, None).is_ok() }
}

fn set_start_with_windows(on: bool) {
    unsafe {
        if on {
            let value: Vec<u16> = command_line().encode_utf16().chain([0]).collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Notch"), REG_SZ.0, Some(value.as_ptr().cast()), (value.len() * 2) as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Notch"));
        }
    }
}

fn pick_video(owner: HWND) -> Option<String> {
    let mut file = [0u16; 1024];
    let filter = w!("Videos\0*.mp4;*.mov;*.wmv;*.m4v;*.avi;*.mkv;*.webm\0All files\0*.*\0");
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if !unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
        return None;
    }
    let n = file.iter().position(|&c| c == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&file[..n]))
}

/// The tray menu. Must be called while the app is not borrowed, because it pumps messages.
fn menu(main: HWND) {
    let Some((chosen_wallpaper, widget_on)) = with_app(|a| (a.config.wallpaper, a.config.widget_on)) else { return };
    let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
    let add = |m: HMENU, id: usize, text: &str, on: bool| unsafe {
        let _ = AppendMenuW(m, MF_STRING | check(on), id, &HSTRING::from(text));
    };
    let chosen = unsafe {
        let (Ok(root), Ok(walls), Ok(items)) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu()) else { return };
        for (i, name) in wallpaper::NAMES.iter().enumerate() {
            add(walls, 100 + i, name, chosen_wallpaper as usize == i);
        }
        add(walls, 110, "Choose video file...", false);
        for (i, name) in widgets::NAMES.iter().enumerate() {
            add(items, 200 + i, name, widget_on[i]);
        }
        let _ = AppendMenuW(root, MF_POPUP, walls.0 as usize, w!("Live wallpaper"));
        let _ = AppendMenuW(root, MF_POPUP, items.0 as usize, w!("Widgets"));
        let _ = AppendMenuW(root, MF_SEPARATOR, 0, None);
        add(root, 300, "Start with Windows", starts_with_windows());
        add(root, 301, "Quit Notch", false);
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let _ = SetForegroundWindow(main);
        let id = TrackPopupMenu(root, TPM_RETURNCMD | TPM_RIGHTBUTTON, cursor.x, cursor.y, None, main, None).0 as usize;
        let _ = DestroyMenu(root);
        id
    };
    match chosen {
        100..=104 => {
            let mut choice = (chosen - 100) as u32;
            let video = with_app(|a| a.config.video.clone()).unwrap_or_default();
            let mut picked = None;
            if choice == 4 && !std::path::Path::new(&video).is_file() {
                picked = pick_video(main);
                if picked.is_none() {
                    choice = chosen_wallpaper;
                }
            }
            with_app(|a| {
                a.config.wallpaper = choice;
                if let Some(v) = picked {
                    a.config.video = v;
                }
                a.config.save();
                a.apply_wallpaper();
            });
        }
        110 => {
            if let Some(v) = pick_video(main) {
                with_app(|a| {
                    a.config.video = v;
                    a.config.wallpaper = 4;
                    a.config.save();
                    a.apply_wallpaper();
                });
            }
        }
        200..=203 => {
            with_app(|a| {
                let k = chosen - 200;
                a.config.widget_on[k] = !a.config.widget_on[k];
                if a.config.widget_on[k] {
                    a.avoid_overlap(k);
                }
                a.config.save();
                a.show_widgets();
            });
        }
        300 => set_start_with_windows(!starts_with_windows()),
        301 => unsafe {
            let _ = DestroyWindow(main);
        },
        _ => {}
    }
}

extern "system" fn main_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            with_app(|a| match wparam.0 {
                TICK => a.tick(),
                ANIMATE => {
                    if !a.island.step(&a.media) {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), ANIMATE);
                        }
                    }
                    a.paint_island();
                }
                DANCE => {
                    if !a.full_screen {
                        a.paint_island();
                    }
                }
                FRAME => {
                    if let Some(w) = &mut a.wallpaper {
                        w.frame(&a.f, 0.033);
                    }
                }
                CLOSE => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), CLOSE);
                    }
                    if !a.tracking && !a.dragging_volume {
                        a.island.open = false;
                        a.island.hover = None;
                        a.animate();
                    }
                }
                _ => {}
            });
        }
        WM_TRAY => {
            let event = lparam.0 as u32;
            if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                menu(hwnd);
            }
        }
        WM_NOTES_SAVED => {
            with_app(|a| {
                a.notes = config::load_notes();
                a.paint_widgets();
            });
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        // Explorer restarted: the tray icon and desktop windows are gone, so start afresh.
        _ if msg == unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) } => {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).arg("--restart").spawn();
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

extern "system" fn plain_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn register(name: PCWSTR, proc_: WNDPROC) {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: proc_,
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: name,
            ..Default::default()
        };
        RegisterClassW(&class);
    }
}

fn create(class: PCWSTR, ex: WINDOW_EX_STYLE, x: i32, y: i32, w: i32, h: i32) -> Result<HWND> {
    unsafe { CreateWindowExW(ex, class, w!("Notch"), WS_POPUP, x, y, w, h, None, None, None, None) }
}

/// Saves a picture of the island and each widget, for checking without a screen capture.
fn snapshot(folder: &std::path::Path) -> Result<()> {
    let f = Factories::new()?;
    let mut media = Media::new();
    media.refresh(&f);
    let mut stats = Stats::default();
    stats.refresh();
    std::thread::sleep(std::time::Duration::from_millis(500));
    stats.refresh();
    let time = now();
    let mut island = Island::new();
    for (name, open) in [("island-closed", false), ("island-open", true)] {
        island.open = open;
        island.settle(&media);
        let s = Surface::new(&f, island::WIDTH as i32, island::HEIGHT as i32, 1.0)?;
        s.paint(&f, |p| island.draw(p, &media, &stats, &time, 1.3));
        let _ = s.save_bmp(&folder.join(format!("{name}.bmp")));
    }
    for (kind, (w, h)) in widgets::SIZES.iter().enumerate() {
        let m = 2.0 * widgets::MARGIN;
        let s = Surface::new(&f, (*w + m) as i32, (*h + m) as i32, 1.0)?;
        s.paint(&f, |p| widgets::draw(p, kind, &media, &stats, &time, &config::load_notes(), 1.3));
        let _ = s.save_bmp(&folder.join(format!("widget{kind}.bmp")));
    }
    Ok(())
}

fn run() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;

        let mut args = std::env::args().skip(1);
        let first = args.next();
        if first.as_deref() == Some("--restart") {
            // Give the previous copy and Explorer a moment.
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
        if first.as_deref() == Some("--snapshot") {
            let folder = std::path::PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
            return snapshot(&folder);
        }

        let _mutex = CreateMutexW(None, true, w!("Local\\NotchRust"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        audio::start();

        register(w!("NotchMain"), Some(main_proc));
        register(w!("NotchIsland"), Some(island_proc));
        register(w!("NotchWidget"), Some(widget_proc));
        register(w!("NotchWallpaper"), Some(plain_proc));
        register(w!("NotchNotes"), Some(notes_proc));

        let scale = GetDpiForSystem() as f32 / 96.0;
        let screen = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let f = Factories::new()?;
        let config = Config::load(screen.0);
        let px = |v: f32| (v * scale).round() as i32;

        let main = create(w!("NotchMain"), WS_EX_TOOLWINDOW, 0, 0, 0, 0)?;
        let (iw, ih) = (px(island::WIDTH), px(island::HEIGHT));
        let island_hwnd = create(
            w!("NotchIsland"),
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            (screen.0 - iw) / 2,
            0,
            iw,
            ih,
        )?;
        let island_surface = Surface::new(&f, iw, ih, scale)?;

        let progman = FindWindowW(w!("Progman"), None).ok();
        let mut all = Vec::new();
        for (kind, (w, h)) in widgets::SIZES.iter().enumerate() {
            let (w, h) = (px(*w), px(*h));
            // Keep saved positions on screen if the resolution changed.
            let (x, y) = config.widget_pos[kind];
            let (x, y) = (x.clamp(0, (screen.0 - w).max(0)), y.clamp(0, (screen.1 - h).max(0)));
            // Saved positions are for the card; the window starts a margin further out.
            let margin = px(widgets::MARGIN);
            let (x, y, w, h) = (x - margin, y - margin, w + 2 * margin, h + 2 * margin);
            let hwnd = create(w!("NotchWidget"), WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, x, y, w, h)?;
            // Owned by the desktop, so "Show desktop" does not hide them.
            if let Some(p) = progman {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, p.0 as isize);
            }
            all.push(Widget { hwnd, surface: Surface::new(&f, w, h, scale)? });
        }

        let mut tray = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: main,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            // icon.png is built into the program; fall back to the plain icon if it fails.
            hIcon: CreateIconFromResourceEx(
                include_bytes!("../icon.png"),
                true,
                0x0003_0000,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            )
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))?,
            ..Default::default()
        };
        for (slot, c) in tray.szTip.iter_mut().zip("Notch".encode_utf16()) {
            *slot = c;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &tray);

        let mut media = Media::new();
        media.refresh(&f);
        let mut stats = Stats::default();
        stats.refresh();
        let mut app = App {
            f,
            scale,
            screen,
            config,
            media,
            stats,
            island: Island::new(),
            island_hwnd,
            island_surface,
            widgets: all,
            wallpaper: None,
            main,
            notes: config::load_notes(),
            ticks: 0,
            full_screen: false,
            tracking: false,
            dragging_volume: false,
            started: std::time::Instant::now(),
        };
        app.island.settle(&app.media);
        app.paint_island();
        let _ = ShowWindow(island_hwnd, SW_SHOWNOACTIVATE);
        for kind in 0..app.widgets.len() {
            if app.config.widget_on[kind] {
                app.avoid_overlap(kind);
            }
        }
        app.config.save();
        app.show_widgets();
        app.apply_wallpaper();
        SetTimer(Some(main), TICK, 500, None);
        APP.set(Some(app));

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        let _ = Shell_NotifyIconW(NIM_DELETE, &tray);
        APP.set(None); // removes the wallpaper window
        let _ = MFShutdown();
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        config::log(&format!("stopped: {e}"));
    }
}
