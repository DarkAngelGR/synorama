//! Notch: island, desktop widgets and live wallpaper. No admin, no injection.
//! Only online.rs uses the network, for the weather and lyrics.
#![windows_subsystem = "windows"]

mod audio;
mod clip;
mod clock;
mod config;
mod draw;
mod island;
mod keys;
mod mixer;
mod notes;
mod online;
mod pages;
mod power;
mod scenes;
mod settings;
mod shelf;
mod shrink;
mod system;
mod town;
mod wallpaper;
mod widgets;

use config::Config;
use draw::{Factories, Surface};
use island::Island;
use pages::{Extras, Page};
use settings::id;
use std::cell::RefCell;
use system::{Media, Stats};
use wallpaper::Wallpaper;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::Power::{RegisterPowerSettingNotification, POWERBROADCAST_SETTING};
use windows::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows::Win32::System::DataExchange::AddClipboardFormatListener;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
pub const WM_NOTES_SAVED: u32 = WM_APP + 2;
const WM_MIXER: u32 = WM_APP + 3;
const WM_ONLINE: u32 = WM_APP + 4;
const WM_SHRUNK: u32 = WM_APP + 5;
/// Notch was started a second time: show the settings.
const WM_AGAIN: u32 = WM_APP + 6;
const WM_MOUSE_LEFT: u32 = 0x02A3; // WM_MOUSELEAVE

const TICK: usize = 1; // 500 ms: refresh information
const ANIMATE: usize = 2; // island animation
const FRAME: usize = 3; // wallpaper, about 30 frames a second
const CLOSE: usize = 4; // delayed island close
const DANCE: usize = 5; // moving parts of the island
const OPEN: usize = 6; // short hover pause before opening
const CLIP: usize = 8; // read the clipboard, again if it was busy
const REST: usize = 9; // a game has been up for a while
const COPY: usize = 10; // the smaller copy is taking long: play the original meanwhile
const BACK: usize = 11; // return to the window the keyboard came from
const LAYOUT: usize = 7; // apply a screen change once things are quiet

const DISPLAY_STATE: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

struct Widget {
    hwnd: HWND,
    surface: Surface,
}

/// What the held mouse button is moving.
#[derive(Clone, PartialEq)]
enum Hold {
    Nothing,
    Volume,
    App(String),
    /// Pressed on shelf files at this point; a drag starts once the mouse moves.
    Files(Vec<std::path::PathBuf>, f32, f32),
}

/// Work that has to wait until the app is free, because Windows calls back into it.
enum After {
    Nothing,
    Copy(String),
    /// Copy this, then paste it into the window that was in front.
    Paste(String),
    DragOut(Vec<std::path::PathBuf>),
    AskTown,
}

/// The island was opened with a shortcut.
#[derive(Clone, Copy)]
struct Keyboard {
    /// The window that was in front.
    from: HWND,
    /// Where the mouse was. Until it moves, it does not take part.
    mouse: POINT,
}

/// On the way back to that window, once the keys have been let go.
#[derive(Clone, Copy)]
struct Back {
    to: HWND,
    paste: bool,
    tries: u32,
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
    /// A game or full-screen video is up (or game mode is on): stay out of the way.
    quiet: bool,
    /// Something really covers the screen, whatever game mode says.
    full: bool,
    /// The wallpaper has been let go until then.
    resting: bool,
    /// The copy of the video that has been made or tried, so it is done only once.
    copy_tried: Option<std::path::PathBuf>,
    playing_copy: Option<std::path::PathBuf>,
    /// The chosen video has not started, because its copy is nearly ready.
    waiting_copy: bool,
    /// The screen is locked, off or the PC is going to sleep.
    asleep: [bool; 3],
    covered: bool,
    tracking: bool,
    hold: Hold,
    /// Files from the shelf are on their way out.
    dragging_out: bool,
    extras: Extras,
    battery: power::Watch,
    clip_tries: u32,
    widget_hover: Option<(usize, widgets::Hit)>,
    frame_timer: bool,
    dance_timer: bool,
    started: std::time::Instant,
    keyboard: Option<Keyboard>,
    back: Option<Back>,
    /// The shortcuts Windows is watching for now, and which of them it accepted.
    keys_live: [Option<keys::Key>; 2],
    keys_ok: [bool; 2],
    settings: Option<settings::Window>,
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
        self.extras.online.at = self.media.position();
        let (island, media, extras, stats) = (&self.island, &self.media, &self.extras, &self.stats);
        self.island_surface.paint(&self.f, |p| island.draw(p, media, extras, stats, &time, seconds));
        self.island_surface.present(self.island_hwnd);
    }

    fn paint_widgets(&mut self) {
        let time = now();
        for (kind, w) in self.widgets.iter().enumerate() {
            if self.config.widget_on[kind] {
                let (media, stats, notes) = (&self.media, &self.stats, &self.notes);
                let hover = self.widget_hover.filter(|(k, _)| *k == kind).map(|(_, h)| h);
                w.surface.paint(&self.f, |p| widgets::draw(p, kind, media, stats, &time, notes, hover));
                w.surface.present(w.hwnd);
            }
        }
    }

    fn animate(&mut self) {
        if !self.island.settled(&self.media) {
            unsafe {
                SetTimer(Some(self.main), ANIMATE, 15, None);
            }
        }
    }

    fn sleeping(&self) -> bool {
        self.asleep.contains(&true)
    }

    fn frame_time(&self) -> u32 {
        self.wallpaper.as_ref().map_or(33, |w| w.interval()) * if self.config.low_fps { 2 } else { 1 }
    }

    /// Runs the fast timers only while something on screen is actually moving.
    fn sync_timers(&mut self) {
        let frame = self.wallpaper.as_ref().is_some_and(|w| w.animated());
        let dance = !self.quiet && !self.sleeping() && (self.media.playing || self.island.open);
        unsafe {
            if frame != self.frame_timer {
                self.frame_timer = frame;
                if frame {
                    SetTimer(Some(self.main), FRAME, self.frame_time(), None);
                } else {
                    let _ = KillTimer(Some(self.main), FRAME);
                }
            }
            if dance != self.dance_timer {
                self.dance_timer = dance;
                if dance {
                    SetTimer(Some(self.main), DANCE, 33, None);
                } else {
                    let _ = KillTimer(Some(self.main), DANCE);
                }
            }
        }
    }

    /// Looks at what is on screen and pauses whatever cannot be seen.
    fn update_state(&mut self) {
        let (full, covered) = if self.sleeping() { (true, true) } else { system::screen_state() };
        let quiet = full || self.config.game_mode;
        shrink::WAIT.store(quiet, std::sync::atomic::Ordering::Relaxed);
        self.covered = covered || quiet;
        if let Some(w) = &mut self.wallpaper {
            w.set_paused(self.covered);
        }
        if quiet != self.quiet {
            self.quiet = quiet;
            if quiet {
                (self.keyboard, self.back, self.island.keys) = (None, None, false);
                (self.island.open, self.island.hover, self.island.dropping) = (false, None, false);
                self.island.settle(&self.media);
            }
            unsafe {
                let _ = ShowWindow(self.island_hwnd, if quiet { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
        }
        // Behind a game a video cannot be seen, so give its graphics memory back.
        // The wait keeps quick trips to the desktop smooth.
        if full != self.full {
            self.full = full;
            unsafe {
                if full {
                    SetTimer(Some(self.main), REST, 10_000, None);
                } else {
                    let _ = KillTimer(Some(self.main), REST);
                }
            }
            if !full && self.resting {
                self.resting = false;
                self.set_wallpaper(self.config.wallpaper);
            }
        }
        audio::listen(!quiet && !self.sleeping() && self.media.playing);
        self.sync_timers();
        self.sync_keys();
    }

    /// Holds the shortcuts only while they can be used, so games get every key.
    fn sync_keys(&mut self) {
        let capturing = self.settings.as_ref().is_some_and(|s| s.view.capturing.is_some());
        let wanted = self.config.shortcuts && !self.quiet && !self.sleeping() && !capturing;
        let wanted = if wanted { self.config.keys } else { [None; 2] };
        if wanted == self.keys_live {
            return;
        }
        for id in 0..2 {
            keys::release(self.main, id);
        }
        for (id, key) in wanted.iter().enumerate() {
            if let Some(key) = key {
                self.keys_ok[id] = key.register(self.main, id);
            }
        }
        self.keys_live = wanted;
    }

    fn close_island(&mut self) {
        (self.keyboard, self.island.keys) = (None, false);
        (self.island.open, self.island.hover) = (false, None);
        self.animate();
        self.paint_island();
    }

    /// A shortcut was pressed. True if the island should now get the keyboard.
    fn shortcut(&mut self, which: usize) -> bool {
        // A game may have come up since the last look.
        self.update_state();
        if self.quiet || self.sleeping() {
            return false;
        }
        let clipboard = which == keys::CLIPBOARD;
        if self.keyboard.is_some() {
            if !clipboard || self.island.page == Page::Clipboard {
                self.go_back(false);
            } else {
                self.show_page(Page::Clipboard);
                self.paint_island();
            }
            return false;
        }
        let mut mouse = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut mouse);
        }
        let front = unsafe { GetForegroundWindow() };
        let from = self.back.take().map_or(front, |b| if front == self.island_hwnd { b.to } else { front });
        self.keyboard = Some(Keyboard { from, mouse });
        self.island.keys = true;
        self.open_island();
        if clipboard {
            self.show_page(Page::Clipboard);
        }
        self.animate();
        self.paint_island();
        true
    }

    /// Closes the island and returns to the window the user was in.
    fn go_back(&mut self, paste: bool) {
        if let Some(k) = self.keyboard {
            self.back = Some(Back { to: k.from, paste, tries: 0 });
            unsafe {
                SetTimer(Some(self.main), BACK, 15, None);
            }
        }
        self.close_island();
    }

    /// A key pressed while the island has the keyboard.
    fn key(&mut self, key: VIRTUAL_KEY) -> After {
        let now = std::time::Instant::now();
        let clips = self.extras.clips.items.len();
        let step = |at: usize, up: bool, last: usize| if up { at.saturating_sub(1) } else { (at + 1).min(last) };
        match (key, self.island.page) {
            (VK_ESCAPE, _) => {
                self.go_back(false);
                return After::Nothing;
            }
            (VK_LEFT | VK_RIGHT | VK_TAB, page) => {
                let back = key == VK_LEFT || (key == VK_TAB && keys::held() & 4 != 0);
                let (at, n) = (pages::TABS.iter().position(|t| t.0 == page).unwrap_or(0), pages::TABS.len());
                self.show_page(pages::TABS[(at + if back { n - 1 } else { 1 }) % n].0);
            }
            (VK_UP | VK_DOWN, Page::Clipboard) => {
                self.island.picked = step(self.island.picked, key == VK_UP, clips.saturating_sub(1));
                self.island.scroll = pages::reveal(self.island.scroll, self.island.picked);
            }
            (VK_RETURN, Page::Clipboard) => return self.paste(self.island.picked),
            (VK_DELETE, Page::Clipboard) => {
                self.extras.clips.remove(self.island.picked);
                self.island.picked = self.island.picked.min(self.extras.clips.items.len().saturating_sub(1));
                self.island.scroll = self.island.scroll.min(pages::furthest(Page::Clipboard, &self.extras));
            }
            (VIRTUAL_KEY(code @ (0x31..=0x35 | 0x61..=0x65)), Page::Clipboard) => return self.paste(self.island.scroll + (code as usize & 0xf) - 1),
            (VK_UP | VK_DOWN, Page::Timer) => self.island.clock.adjust(key == VK_UP),
            (VK_SPACE | VK_RETURN, Page::Timer) => {
                self.island.alarm = false;
                self.island.clock.toggle(now);
            }
            (VK_SPACE, Page::Home | Page::Lyrics) => self.media.toggle(),
            (VK_UP | VK_DOWN, Page::Home) => system::set_volume(system::volume().0 + if key == VK_UP { 0.05 } else { -0.05 }),
            (VK_UP | VK_DOWN, page) => self.island.scroll = step(self.island.scroll, key == VK_UP, pages::furthest(page, &self.extras)),
            _ => return After::Nothing,
        }
        self.animate();
        self.paint_island();
        After::Nothing
    }

    fn paste(&mut self, i: usize) -> After {
        self.extras.clips.items.get(i).map_or(After::Nothing, |text| After::Paste(text.clone()))
    }

    fn tick(&mut self) {
        self.update_state();
        let finished = self.island.timer_finished();
        if self.quiet || self.sleeping() {
            return;
        }
        if finished || (self.island.alarm && self.ticks % 20 == 0) {
            unsafe {
                let _ = MessageBeep(MB_ICONASTERISK);
            }
        }
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % 2 == 0 {
            self.media.refresh(&self.f);
            self.stats.refresh();
            if self.island.open && self.island.page == Page::Sound {
                self.extras.mixer.refresh();
            }
            self.extras.online.keep_fresh();
            self.show_outside();
            self.paint_settings();
            if self.island.open && self.island.page == Page::Lyrics {
                self.extras.online.want_lyrics(&self.media.title, &self.media.artist, self.media.length);
            }
            // Checked even with messages off, so turning them on does not report old news.
            if let Some(notice) = self.battery.check(power::read()).filter(|_| self.config.alerts) {
                self.island.say(notice);
            }
            if !self.covered {
                self.paint_widgets();
            }
        }
        self.animate();
        if self.ticks % 2 == 0 || !self.island.settled(&self.media) {
            self.paint_island();
        }
        if wallpaper::VIDEO_FAILED.swap(false, std::sync::atomic::Ordering::Relaxed) {
            if let Some(copy) = self.playing_copy.take() {
                // Only the copy is bad: go back to the original.
                self.wallpaper = None;
                let _ = std::fs::remove_file(&copy);
                self.copy_tried = Some(copy);
                self.set_wallpaper(4);
            } else {
                self.balloon("That video could not be played. Showing Waves instead.");
                self.set_wallpaper(1);
            }
        }
        // Explorer may have restarted and taken the wallpaper window with it.
        let lost = self.wallpaper.as_ref().is_some_and(|w| unsafe { !IsWindow(Some(w.hwnd)).as_bool() });
        if lost {
            self.wallpaper = None;
            self.set_wallpaper(self.config.wallpaper);
        }
    }

    /// The screen-sized copy of the chosen video if there is one. Otherwise the video itself,
    /// while a copy is made in the background. None means: wait a moment for the copy.
    fn video_to_play(&mut self) -> Option<String> {
        (self.playing_copy, self.waiting_copy) = (None, false);
        let video = std::path::PathBuf::from(&self.config.video);
        let Some(copy) = shrink::place(&video, self.screen) else { return Some(self.config.video.clone()) };
        if copy.is_file() {
            self.playing_copy = Some(copy.clone());
            return Some(copy.to_string_lossy().into_owned());
        }
        if self.copy_tried.as_ref() != Some(&copy) {
            self.copy_tried = Some(copy.clone());
            let (screen, main) = (self.screen, self.main.0 as isize);
            std::thread::spawn(move || {
                let made = match shrink::make(&video, &copy, screen) {
                    Ok(shrink::Outcome::Made) => {
                        shrink::tidy(Some(&copy));
                        true
                    }
                    Ok(shrink::Outcome::Fine) => {
                        shrink::tidy(None);
                        false
                    }
                    Err(e) => {
                        config::log(&format!("could not make a smaller copy of the video, playing it as it is: {e}"));
                        false
                    }
                };
                unsafe {
                    let _ = PostMessageW(Some(HWND(main as _)), WM_SHRUNK, WPARAM(made as usize), LPARAM(0));
                }
            });
            // Starting a huge video only to replace it a second later would leave memory in use.
            self.waiting_copy = true;
            unsafe {
                SetTimer(Some(self.main), COPY, 5000, None);
            }
            return None;
        }
        Some(self.config.video.clone())
    }

    /// Switches wallpaper, keeping the old one if the new one cannot start.
    fn set_wallpaper(&mut self, choice: u32) {
        let had = self.wallpaper.is_some();
        if choice == 0 {
            self.wallpaper = None;
            if had {
                // Repaint the ordinary wallpaper.
                unsafe {
                    let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, None, SPIF_SENDCHANGE);
                }
            }
        } else {
            let Some(video) = (if choice == 4 { self.video_to_play() } else { Some(String::new()) }) else {
                if self.config.wallpaper != 4 {
                    self.config.wallpaper = 4;
                    self.config.save();
                }
                return;
            };
            match Wallpaper::new(choice, &video, self.screen.0, self.screen.1) {
                Ok(mut w) => {
                    w.frame(0.0);
                    w.set_paused(self.covered);
                    self.wallpaper = Some(w);
                }
                Err(e) => {
                    config::log(&format!("wallpaper failed: {e}"));
                    self.balloon("That wallpaper could not start, so the old one was kept.");
                    return;
                }
            }
        }
        if self.config.wallpaper != choice {
            self.config.wallpaper = choice;
            self.config.save();
        }
        // The timer speed may have changed.
        if self.frame_timer {
            self.frame_timer = false;
            unsafe {
                let _ = KillTimer(Some(self.main), FRAME);
            }
        }
        self.sync_timers();
    }

    fn balloon(&self, message: &str) {
        let mut data = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.main, uID: 1, uFlags: NIF_INFO, ..Default::default() };
        let fill = |slot: &mut [u16], text: &str| {
            let end = slot.len() - 1;
            for (s, c) in slot[..end].iter_mut().zip(text.encode_utf16()) {
                *s = c;
            }
        };
        fill(&mut data.szInfo, message);
        fill(&mut data.szInfoTitle, "Notch");
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    fn place_widget(&self, kind: usize, (x, y): (i32, i32)) {
        let margin = (widgets::MARGIN * self.scale).round() as i32;
        unsafe {
            let _ = SetWindowPos(self.widgets[kind].hwnd, None, x - margin, y - margin, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    /// Keeps a saved position inside the part of the screen the taskbar does not cover.
    fn on_screen(&self, kind: usize, (x, y): (i32, i32)) -> (i32, i32) {
        let area = work_area(self.screen);
        let w = (widgets::SIZES[kind].0 * self.scale).round() as i32;
        let h = (widgets::SIZES[kind].1 * self.scale).round() as i32;
        (x.clamp(area.left, (area.right - w).max(area.left)), y.clamp(area.top, (area.bottom - h).max(area.top)))
    }

    /// Lines a dropped widget up with its neighbours and the screen edges.
    fn snap(&self, kind: usize, (x, y): (i32, i32)) -> (i32, i32) {
        let px = |v: f32| (v * self.scale).round() as i32;
        let (near, gap) = (px(12.0), px(16.0));
        let size = |k: usize| (px(widgets::SIZES[k].0), px(widgets::SIZES[k].1));
        let (w, h) = size(kind);
        let area = work_area(self.screen);
        let mut xs = vec![area.left + gap, area.right - w - gap];
        let mut ys = vec![area.top + gap, area.bottom - h - gap];
        for k in (0..self.widgets.len()).filter(|&k| k != kind && self.config.widget_on[k]) {
            let ((ox, oy), (ow, oh)) = (self.config.widget_pos[k], size(k));
            xs.extend([ox, ox + ow - w, ox + ow + gap, ox - w - gap]);
            ys.extend([oy, oy + oh - h, oy + oh + gap, oy - h - gap]);
        }
        let pick = |value: i32, options: Vec<i32>| options.into_iter().filter(|o| (o - value).abs() <= near).min_by_key(|o| (o - value).abs()).unwrap_or(value);
        self.on_screen(kind, (pick(x, xs), pick(y, ys)))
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
            self.on_screen(kind, pos) == pos && others.iter().all(|b| a.2 <= b.0 || a.0 >= b.2 || a.3 <= b.1 || a.1 >= b.3)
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
            self.place_widget(kind, pos);
        }
    }

    /// Rebuilds everything that depends on the screen size or scaling.
    fn relayout(&mut self) {
        let (scale, screen) = unsafe { (GetDpiForSystem() as f32 / 96.0, (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))) };
        let changed = screen != self.screen || scale != self.scale;
        (self.scale, self.screen) = (scale, screen);
        let px = |v: f32| (v * scale).round() as i32;
        if changed {
            // It would be the wrong size. Posted, because the app is busy here.
            if let Some(s) = &self.settings {
                unsafe {
                    let _ = PostMessageW(Some(s.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            let (iw, ih) = (px(island::WIDTH), px(island::HEIGHT));
            if let Ok(s) = Surface::new(&self.f, iw, ih, scale) {
                self.island_surface = s;
                unsafe {
                    let _ = SetWindowPos(self.island_hwnd, None, (screen.0 - iw) / 2, 0, iw, ih, SWP_NOACTIVATE | SWP_NOZORDER);
                }
            }
            for kind in 0..self.widgets.len() {
                let m = 2.0 * widgets::MARGIN;
                let (w, h) = (px(widgets::SIZES[kind].0 + m), px(widgets::SIZES[kind].1 + m));
                if let Ok(s) = Surface::new(&self.f, w, h, scale) {
                    self.widgets[kind].surface = s;
                }
            }
            self.wallpaper = None;
            self.set_wallpaper(self.config.wallpaper);
        }
        // Saved positions are left alone, so widgets return when the old resolution does.
        for kind in 0..self.widgets.len() {
            self.place_widget(kind, self.on_screen(kind, self.config.widget_pos[kind]));
        }
        self.paint_island();
        self.paint_widgets();
    }
    fn show_widgets(&mut self) {
        for (kind, w) in self.widgets.iter().enumerate() {
            unsafe {
                let _ = ShowWindow(w.hwnd, if self.config.widget_on[kind] { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
        self.paint_widgets();
    }

    fn widget_of(&self, hwnd: HWND) -> Option<usize> {
        self.widgets.iter().position(|w| w.hwnd == hwnd)
    }

    fn set_volume_from(&mut self, x: f32) {
        let bar = island::volume_bar(self.media.has_song());
        system::set_volume((x - bar.x) / bar.w);
        self.paint_island();
    }

    fn show_page(&mut self, page: Page) {
        self.island.show_page(page);
        if page == Page::Sound {
            self.extras.mixer.refresh();
        }
        if page == Page::Lyrics {
            self.extras.online.retry_lyrics();
            self.extras.online.want_lyrics(&self.media.title, &self.media.artist, self.media.length);
        }
        self.animate();
    }

    /// Puts the temperature on the closed island.
    fn show_outside(&mut self) {
        let online = &self.extras.online;
        self.island.outside = online.current().map(|w| (online::describe(w.code, w.daylight).0, online.degrees(w.now)));
    }

    fn save_town(&mut self) {
        let town = self.extras.online.town.as_ref();
        self.config.town = town.map(|t| format!("{}|{:.2}|{:.2}", t.name, t.latitude, t.longitude)).unwrap_or_default();
        self.config.save();
    }

    fn set_app_level(&mut self, name: &str, x: f32) {
        let bar = pages::app_bar();
        self.extras.mixer.set_level(name, (x - bar.x) / bar.w);
        self.paint_island();
    }

    /// Carries out a click on the open island.
    fn click(&mut self, hit: island::Hit, x: f32, y: f32) -> After {
        use island::Hit::*;
        let now = std::time::Instant::now();
        let files = |a: &App| a.extras.shelf.items.iter().map(|i| i.path.clone()).collect::<Vec<_>>();
        match hit {
            Seek => {
                let bar = island::seek_bar();
                self.media.seek((x - bar.x) / bar.w);
            }
            Previous => self.media.previous(),
            Play => self.media.toggle(),
            Next => self.media.next(),
            Mute => system::toggle_mute(),
            Volume => {
                self.hold = Hold::Volume;
                self.set_volume_from(x);
            }
            Tab(page) => self.show_page(page),
            Clip(i) => {
                if let Some(text) = self.extras.clips.items.get(i) {
                    if self.keyboard.is_some() {
                        return After::Paste(text.clone());
                    }
                    self.extras.copied = Some(now);
                    self.island.scroll = 0;
                    return After::Copy(text.clone());
                }
            }
            ClipRemove(i) => self.extras.clips.remove(i),
            ClipClear => self.extras.clips.items.clear(),
            ClipSwitch => self.switch_clipboard(),
            Shelf(i) => {
                if let Some(item) = self.extras.shelf.items.get(i) {
                    self.hold = Hold::Files(vec![item.path.clone()], x, y);
                }
            }
            ShelfAll => self.hold = Hold::Files(files(self), x, y),
            ShelfRemove(i) => self.extras.shelf.remove(i),
            ShelfClear => self.extras.shelf.clear(),
            Speaker(i) => self.extras.mixer.use_device(i),
            AppMute(i) => self.extras.mixer.toggle_mute(i),
            AppLevel(i) => {
                if let Some(name) = self.extras.mixer.apps.get(i).map(|a| a.name.clone()) {
                    self.set_app_level(&name, x);
                    self.hold = Hold::App(name);
                }
            }
            View(kind) => self.island.clock.view = kind,
            Preset(i) => self.island.clock.preset(clock::PRESETS[i], now),
            StartPause => {
                self.island.alarm = false;
                self.island.clock.toggle(now);
            }
            Reset => self.island.clock.reset(),
            Units => self.switch_units(),
            Town => return After::AskTown,
            Lyric(i) => {
                if let online::Lyrics::Timed(lines) = &self.extras.online.lyrics {
                    if let Some((start, _)) = lines.get(i).filter(|_| self.media.length > 0.0) {
                        self.media.seek((start / self.media.length) as f32);
                    }
                }
            }
        }
        // The list may have become shorter.
        self.island.scroll = self.island.scroll.min(pages::furthest(self.island.page, &self.extras));
        self.island.picked = self.island.picked.min(self.extras.clips.items.len().saturating_sub(1));
        After::Nothing
    }

    fn switch_units(&mut self) {
        self.config.fahrenheit = !self.config.fahrenheit;
        self.extras.online.fahrenheit = self.config.fahrenheit;
        self.config.save();
        self.show_outside();
        self.paint_island();
    }

    /// Turning it off also forgets what was copied.
    fn switch_clipboard(&mut self) {
        self.config.clipboard = !self.config.clipboard;
        self.extras.clips_on = self.config.clipboard;
        self.extras.clips.items.clear();
        self.config.save();
    }

    /// Files dragged over, away from, or onto the island. Returns whether they are welcome.
    fn files(&mut self, drag: shelf::Drag) -> bool {
        if self.quiet || self.dragging_out {
            return false;
        }
        match drag {
            shelf::Drag::Over => {
                unsafe {
                    let _ = KillTimer(Some(self.main), CLOSE);
                }
                self.open_island();
                self.show_page(Page::Shelf);
                self.island.dropping = true;
            }
            shelf::Drag::Left => self.end_drop(350),
            shelf::Drag::Dropped(paths) => {
                self.extras.shelf.add(&self.f, paths);
                self.island.scroll = pages::furthest(Page::Shelf, &self.extras);
                self.end_drop(1500);
            }
        }
        self.paint_island();
        true
    }

    fn end_drop(&mut self, wait: u32) {
        self.island.dropping = false;
        unsafe {
            SetTimer(Some(self.main), CLOSE, wait, None);
        }
    }

    fn open_island(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.main), OPEN);
        }
        if !self.island.open {
            self.island.open = true;
            // Lyrics stay up if that was the last thing shown.
            let lyrics = self.island.page == Page::Lyrics && self.media.has_song();
            self.show_page(if lyrics { Page::Lyrics } else { Page::Home });
            self.island.alarm = false;
            self.island.volume_until = None;
            self.media.refresh(&self.f);
            self.stats.refresh();
            self.sync_timers();
            self.animate();
        }
    }
}

fn work_area(screen: (i32, i32)) -> RECT {
    let mut r = RECT { left: 0, top: 0, right: screen.0, bottom: screen.1 };
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&mut r as *mut RECT).cast()), Default::default());
    }
    r
}

fn point(lparam: LPARAM, scale: f32) -> (f32, f32) {
    let x = (lparam.0 & 0xffff) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xffff) as i16 as f32;
    (x / scale, y / scale)
}

/// Called by the town window when Enter is pressed.
pub fn town_typed(name: &str) {
    with_app(|a| {
        a.extras.online.set_town(name);
        if name.trim().is_empty() {
            a.save_town();
        }
        a.show_outside();
        a.animate();
        a.paint_island();
    });
}

fn ask_town() {
    let now = with_app(|a| a.extras.online.town.as_ref().map(|t| t.name.clone())).flatten();
    town::open(&now.unwrap_or_default());
}

/// Does the part of a click or drag that must happen while the app is free.
fn finish(hwnd: HWND, after: After) {
    match after {
        After::Nothing => {}
        After::AskTown => ask_town(),
        After::Copy(text) => {
            if let Some(main) = with_app(|a| a.main) {
                if !clip::write(main, &text) {
                    with_app(|a| a.extras.copied = None);
                }
            }
        }
        After::Paste(text) => {
            if let Some(main) = with_app(|a| a.main) {
                let copied = clip::write(main, &text);
                with_app(|a| a.go_back(copied));
            }
        }
        After::DragOut(paths) => {
            let result = unsafe {
                let _ = ReleaseCapture();
                // Returns once the files have been dropped somewhere.
                shelf::drag_out(&paths)
            };
            with_app(|a| {
                (a.dragging_out, a.tracking) = (false, false);
                if let Err(e) = result {
                    config::log(&format!("could not drag from the shelf: {e}"));
                    a.balloon("That file could not be found. It may have been moved or deleted.");
                }
                unsafe {
                    SetTimer(Some(a.main), CLOSE, 350, None);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            });
        }
    }
}

/// Runs every few milliseconds after the keyboard is done with the island.
fn go_back_step() {
    let Some(Some((main, back))) = with_app(|a| {
        if let Some(b) = &mut a.back {
            b.tries += 1;
        }
        a.back.map(|b| (a.main, b))
    }) else {
        return stop_going_back("");
    };
    let island = with_app(|a| a.island_hwnd).unwrap_or_default();
    let exists = unsafe { IsWindow(Some(back.to)).as_bool() } && back.to != main;
    let text = if back.paste { "Copied, press Ctrl+V" } else { "" };
    if !exists || back.tries > 130 {
        return stop_going_back(text);
    }
    if !keys::hands_off() {
        return;
    }
    if !keys::in_front(back.to) {
        // Only from the island: if the user has gone elsewhere, leave them there.
        if unsafe { GetForegroundWindow() } != island && back.tries > 20 {
            return stop_going_back(text);
        }
        keys::bring_forward(back.to);
        return;
    }
    let desktop = matches!(system::class_of(back.to).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd");
    if !back.paste || desktop || system::is_game(back.to) {
        return stop_going_back(if desktop { text } else { "" });
    }
    stop_going_back(if keys::press_paste() { "" } else { text });
}

fn stop_going_back(text: &str) {
    with_app(|a| {
        a.back = None;
        unsafe {
            let _ = KillTimer(Some(a.main), BACK);
        }
        if !text.is_empty() {
            a.island.say(mixer::Notice { icon: "\u{E77F}", text: text.into() });
            a.animate();
        }
    });
}

extern "system" fn island_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let mut after = After::Nothing;
            with_app(|a| {
                let (x, y) = point(lparam, a.scale);
                if !a.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    unsafe {
                        a.tracking = TrackMouseEvent(&mut t).is_ok();
                        let _ = KillTimer(Some(a.main), CLOSE);
                        // A pause, so brushing past on the way to a browser tab does nothing.
                        if !a.island.open {
                            SetTimer(Some(a.main), OPEN, 160, None);
                        }
                    }
                }
                match a.hold.clone() {
                    Hold::Volume => a.set_volume_from(x),
                    Hold::App(name) => a.set_app_level(&name, x),
                    Hold::Files(paths, px, py) if (x - px).abs() + (y - py).abs() > 6.0 => {
                        a.hold = Hold::Nothing;
                        a.dragging_out = true;
                        after = After::DragOut(paths);
                    }
                    _ => {}
                }
                let hover = a.island.hit(&a.media, &a.extras, x, y);
                if let Some(k) = a.keyboard {
                    // Windows reports a move when the island opens under a still mouse.
                    let mut at = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut at);
                    }
                    if at == k.mouse {
                        return;
                    }
                    if let Some(island::Hit::Clip(i) | island::Hit::ClipRemove(i)) = hover {
                        a.island.picked = i;
                    }
                }
                if hover != a.island.hover {
                    a.island.hover = hover;
                    a.paint_island();
                }
            });
            finish(hwnd, after);
        }
        WM_MOUSE_LEFT => {
            with_app(|a| {
                a.tracking = false;
                if a.island.hover.take().is_some() {
                    a.paint_island();
                }
                unsafe {
                    let _ = KillTimer(Some(a.main), OPEN);
                    SetTimer(Some(a.main), CLOSE, 350, None);
                }
            });
        }
        WM_LBUTTONDOWN => {
            let (mut after, mut holding) = (After::Nothing, false);
            with_app(|a| {
                let (x, y) = point(lparam, a.scale);
                if !a.island.open {
                    a.open_island();
                    a.paint_island();
                    return;
                }
                if let Some(hit) = a.island.hit(&a.media, &a.extras, x, y) {
                    after = a.click(hit, x, y);
                }
                holding = a.hold != Hold::Nothing;
                a.animate();
                a.paint_island();
            });
            if holding {
                unsafe {
                    SetCapture(hwnd);
                }
            }
            finish(hwnd, after);
        }
        WM_KEYDOWN => {
            let after = with_app(|a| if a.keyboard.is_some() { a.key(VIRTUAL_KEY(wparam.0 as u16)) } else { After::Nothing });
            finish(hwnd, after.unwrap_or(After::Nothing));
        }
        // Alt is often still down from the shortcut and must not open a window menu. F4 closes.
        WM_SYSKEYDOWN | WM_SYSKEYUP | WM_SYSCHAR => {
            if msg == WM_SYSKEYDOWN && wparam.0 == VK_F4.0 as usize {
                with_app(|a| a.go_back(false));
            }
        }
        // The user went to another window.
        WM_ACTIVATE if wparam.0 & 0xffff == 0 => {
            with_app(|a| {
                if a.keyboard.take().is_some() {
                    a.island.keys = false;
                    if a.tracking {
                        a.paint_island();
                    } else {
                        a.close_island();
                    }
                }
            });
        }
        // Dragging also ends if Windows takes the mouse away.
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            with_app(|a| a.hold = Hold::Nothing);
        }
        WM_MBUTTONDOWN => {
            with_app(|a| {
                a.media.toggle();
                a.paint_island();
            });
        }
        WM_LBUTTONUP => {
            let held = with_app(|a| std::mem::replace(&mut a.hold, Hold::Nothing)).unwrap_or(Hold::Nothing);
            if held != Hold::Nothing {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            // A click without a drag shows a single file in its folder.
            if let Hold::Files(paths, x, y) = held {
                let single = with_app(|a| matches!(a.island.hit(&a.media, &a.extras, x, y), Some(island::Hit::Shelf(_))));
                if single == Some(true) {
                    paths.iter().for_each(|p| shelf::reveal(p));
                }
            }
        }
        WM_MOUSEWHEEL => {
            let up = ((wparam.0 >> 16) & 0xffff) as i16 > 0;
            with_app(|a| {
                if a.island.open && a.island.page != Page::Home {
                    if a.island.page == Page::Timer {
                        a.island.clock.adjust(up);
                    } else {
                        let furthest = pages::furthest(a.island.page, &a.extras);
                        a.island.scroll = if up { a.island.scroll.saturating_sub(1) } else { (a.island.scroll + 1).min(furthest) };
                        a.island.hover = None;
                    }
                    a.paint_island();
                    return;
                }
                system::set_volume(system::volume().0 + if up { 0.02 } else { -0.02 });
                if !a.island.open {
                    a.island.volume_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(1500));
                    unsafe {
                        let _ = KillTimer(Some(a.main), OPEN);
                    }
                    a.animate();
                }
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
        // Everything except buttons drags the widget, unless widgets are locked.
        WM_NCHITTEST => {
            let mut p = POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: ((lparam.0 >> 16) & 0xffff) as i16 as i32 };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut p);
            }
            let fixed = with_app(|a| {
                let (x, y) = (p.x as f32 / a.scale - widgets::MARGIN, p.y as f32 / a.scale - widgets::MARGIN);
                a.config.locked || a.widget_of(hwnd).is_some_and(|k| widgets::hit(k, x, y, &a.notes).is_some())
            })
            .unwrap_or(false);
            return LRESULT(if fixed { HTCLIENT } else { HTCAPTION } as isize);
        }
        WM_MOUSEMOVE => {
            with_app(|a| {
                let Some(k) = a.widget_of(hwnd) else { return };
                let (x, y) = point(lparam, a.scale);
                let hover = widgets::hit(k, x - widgets::MARGIN, y - widgets::MARGIN, &a.notes).map(|h| (k, h));
                if hover != a.widget_hover {
                    a.widget_hover = hover;
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    a.paint_widgets();
                }
            });
        }
        WM_MOUSE_LEFT => {
            with_app(|a| {
                if a.widget_hover.take().is_some() {
                    a.paint_widgets();
                }
            });
        }
        WM_EXITSIZEMOVE => {
            with_app(|a| {
                if let Some(k) = a.widget_of(hwnd) {
                    let mut r = RECT::default();
                    unsafe {
                        let _ = GetWindowRect(hwnd, &mut r);
                    }
                    let margin = (widgets::MARGIN * a.scale).round() as i32;
                    let pos = a.snap(k, (r.left + margin, r.top + margin));
                    a.config.widget_pos[k] = pos;
                    a.place_widget(k, pos);
                    a.config.save();
                }
            });
        }
        WM_LBUTTONDOWN => {
            let hit = with_app(|a| {
                let (x, y) = point(lparam, a.scale);
                let (x, y) = (x - widgets::MARGIN, y - widgets::MARGIN);
                let hit = a.widget_of(hwnd).and_then(|k| widgets::hit(k, x, y, &a.notes));
                match hit {
                    Some(widgets::Hit::Previous) => a.media.previous(),
                    Some(widgets::Hit::Play) => a.media.toggle(),
                    Some(widgets::Hit::Next) => a.media.next(),
                    Some(widgets::Hit::Seek) => {
                        let bar = widgets::seek_bar();
                        a.media.seek((x - bar.x) / bar.w);
                    }
                    // While the editor is open it owns the text.
                    Some(widgets::Hit::Check(line)) if !notes::is_open() => {
                        let changed = config::toggle_check(&a.notes, line);
                        if config::save_notes(&changed) {
                            a.notes = changed;
                        }
                    }
                    _ => {}
                }
                a.paint_widgets();
                hit
            })
            .flatten();
            if matches!(hit, Some(widgets::Hit::Notes | widgets::Hit::Check(_))) && (matches!(hit, Some(widgets::Hit::Notes)) || notes::is_open()) {
                notes::open();
            }
        }        WM_NCRBUTTONUP | WM_RBUTTONUP => {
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
    let Some(c) = with_app(|a| a.config.clone()) else { return };
    let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
    let add = |m: HMENU, id: usize, text: &str, on: bool| unsafe {
        let _ = AppendMenuW(m, MF_STRING | check(on), id, &HSTRING::from(text));
    };
    let chosen = unsafe {
        let (Ok(root), Ok(walls), Ok(items)) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu()) else { return };
        for (i, name) in wallpaper::NAMES.iter().enumerate() {
            add(walls, id::WALLPAPER + i, name, c.wallpaper as usize == i);
        }
        for (i, name) in widgets::NAMES.iter().enumerate() {
            add(items, id::WIDGET + i, name, c.widget_on[i]);
        }
        add(root, id::SETTINGS, "Settings...", false);
        let _ = AppendMenuW(root, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(root, MF_POPUP, walls.0 as usize, w!("Live wallpaper"));
        let _ = AppendMenuW(root, MF_POPUP, items.0 as usize, w!("Widgets"));
        add(root, id::GAME_MODE, "Game mode", c.game_mode);
        let _ = AppendMenuW(root, MF_SEPARATOR, 0, None);
        add(root, id::QUIT, "Quit Notch", false);
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let _ = SetForegroundWindow(main);
        let id = TrackPopupMenu(root, TPM_RETURNCMD | TPM_RIGHTBUTTON, cursor.x, cursor.y, None, main, None).0 as usize;
        let _ = DestroyMenu(root);
        id
    };
    command(main, chosen);
    with_app(|a| a.paint_settings());
}

/// Carries out a choice from the tray menu or the settings window, also while the app is free.
fn command(owner: HWND, chosen: usize) {
    match chosen {
        100..=104 => {
            let mut choice = (chosen - id::WALLPAPER) as u32;
            let video = with_app(|a| a.config.video.clone()).unwrap_or_default();
            let mut picked = None;
            if choice == 4 && !std::path::Path::new(&video).is_file() {
                picked = pick_video(owner);
                if picked.is_none() {
                    choice = with_app(|a| a.config.wallpaper).unwrap_or_default();
                }
            }
            with_app(|a| {
                if let Some(v) = picked {
                    a.config.video = v;
                    a.config.save();
                }
                a.set_wallpaper(choice);
            });
        }
        id::VIDEO => {
            if let Some(v) = pick_video(owner) {
                with_app(|a| {
                    a.config.video = v;
                    a.config.save();
                    a.set_wallpaper(4);
                });
            }
        }
        id::LOW_FPS => {
            with_app(|a| {
                a.config.low_fps = !a.config.low_fps;
                a.config.save();
                a.set_wallpaper(a.config.wallpaper);
            });
        }
        id::LOCK => {
            with_app(|a| {
                a.config.locked = !a.config.locked;
                a.config.save();
            });
        }
        id::RESET => {
            with_app(|a| {
                a.config.widget_pos = config::default_positions(a.screen.0, a.scale);
                a.config.save();
                for k in 0..a.widgets.len() {
                    a.place_widget(k, a.config.widget_pos[k]);
                }
            });
        }
        id::GAME_MODE => {
            with_app(|a| {
                a.config.game_mode = !a.config.game_mode;
                a.config.save();
                a.update_state();
                a.paint_island();
            });
        }
        id::CLIPBOARD => {
            with_app(|a| {
                a.switch_clipboard();
                a.paint_island();
            });
        }
        id::TOWN => ask_town(),
        id::SETTINGS => settings::open(),
        id::UNITS => {
            with_app(|a| a.switch_units());
        }
        id::SHORTCUTS => {
            with_app(|a| {
                a.config.shortcuts = !a.config.shortcuts;
                a.config.save();
                a.sync_keys();
            });
        }
        id::LYRICS => {
            with_app(|a| {
                a.config.lyrics = !a.config.lyrics;
                a.extras.online.lyrics_on = a.config.lyrics;
                a.config.save();
                if a.island.page == Page::Lyrics {
                    a.island.show_page(Page::Home);
                }
            });
        }
        id::ALERTS => {
            with_app(|a| {
                a.config.alerts = !a.config.alerts;
                a.config.save();
            });
        }
        200..=203 => {
            with_app(|a| {
                let k = chosen - id::WIDGET;
                a.config.widget_on[k] = !a.config.widget_on[k];
                if a.config.widget_on[k] {
                    a.avoid_overlap(k);
                }
                a.config.save();
                a.show_widgets();
            });
        }
        id::STARTUP => set_start_with_windows(!starts_with_windows()),
        id::QUIT => unsafe {
            if let Some(main) = with_app(|a| a.main) {
                let _ = DestroyWindow(main);
            }
        },
        _ => {}
    }
}

extern "system" fn main_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MIXER => {
            with_app(|a| {
                let hold = matches!(a.hold, Hold::App(_));
                for notice in a.extras.mixer.collect(hold) {
                    if a.config.alerts && !a.quiet {
                        a.island.say(notice);
                    }
                }
                a.island.scroll = a.island.scroll.min(pages::furthest(a.island.page, &a.extras));
                a.animate();
                a.paint_island();
            });
        }
        WM_SHRUNK => {
            with_app(|a| {
                if a.config.wallpaper == 4 && a.playing_copy.is_none() && !a.resting && (a.waiting_copy || wparam.0 == 1) {
                    a.set_wallpaper(4);
                }
            });
        }
        WM_ONLINE => {
            with_app(|a| {
                if a.extras.online.collect() {
                    a.save_town();
                }
                // Say so if a typed town could not be found and the page is not open to show it.
                if !a.extras.online.trouble.is_empty() && a.extras.online.town.is_none() && !a.island.open {
                    a.balloon(a.extras.online.trouble);
                }
                a.show_outside();
                a.animate();
                a.paint_island();
            });
        }
        WM_HOTKEY => {
            if with_app(|a| a.shortcut(wparam.0.saturating_sub(1))) == Some(true) {
                let island = with_app(|a| a.island_hwnd).unwrap_or_default();
                if !keys::bring_forward(island) {
                    // Still useful with the mouse, and it closes by itself.
                    with_app(|a| {
                        (a.keyboard, a.island.keys) = (None, false);
                        a.paint_island();
                        unsafe {
                            SetTimer(Some(a.main), CLOSE, 4000, None);
                        }
                    });
                }
            }
        }
        WM_TIMER if wparam.0 == BACK => go_back_step(),
        WM_AGAIN => settings::open(),
        WM_CLIPBOARDUPDATE => {
            with_app(|a| a.clip_tries = 0);
            // A short wait lets the program that copied finish.
            unsafe {
                SetTimer(Some(hwnd), CLIP, 60, None);
            }
        }
        WM_TIMER if wparam.0 == CLIP => {
            if with_app(|a| a.config.clipboard) != Some(true) {
                unsafe {
                    let _ = KillTimer(Some(hwnd), CLIP);
                }
                return LRESULT(0);
            }
            // Read while the app is free: a slow program can make this call back.
            let found = clip::read(hwnd);
            with_app(|a| {
                a.clip_tries += 1;
                if !matches!(found, clip::Read::Busy) || a.clip_tries > 8 {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), CLIP);
                    }
                }
                if let clip::Read::Text(text) = found {
                    a.extras.clips.add(text);
                    if a.island.open {
                        a.paint_island();
                    }
                }
            });
        }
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
                DANCE => a.paint_island(),
                COPY => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), COPY);
                    }
                    if a.waiting_copy && a.config.wallpaper == 4 && !a.resting {
                        a.set_wallpaper(4);
                    }
                }
                REST => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), REST);
                    }
                    if a.full && a.wallpaper.as_ref().is_some_and(|w| w.is_video()) {
                        a.wallpaper = None;
                        a.resting = true;
                        a.sync_timers();
                    }
                }
                FRAME => {
                    let step = a.frame_time() as f32 / 1000.0;
                    if let Some(w) = &mut a.wallpaper {
                        w.frame(step);
                    }
                }
                OPEN => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), OPEN);
                    }
                    if a.tracking {
                        a.open_island();
                    }
                }
                LAYOUT => {
                    // Games change resolution too; wait until they are gone.
                    if !a.quiet {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), LAYOUT);
                        }
                        a.relayout();
                    }
                }                CLOSE => {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), CLOSE);
                    }
                    if !a.tracking && a.hold == Hold::Nothing && !a.island.dropping && a.keyboard.is_none() {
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
        WM_DISPLAYCHANGE | WM_DPICHANGED => unsafe {
            SetTimer(Some(hwnd), LAYOUT, 1500, None);
        },
        // Lock and unlock.
        0x02B1 if wparam.0 == 7 || wparam.0 == 8 => {
            with_app(|a| {
                a.asleep[0] = wparam.0 == 7;
                a.update_state();
            });
        }
        WM_POWERBROADCAST => {
            with_app(|a| {
                match wparam.0 {
                    // Going to sleep, and waking up.
                    4 => a.asleep[1] = true,
                    0x12 => a.asleep[1] = false,
                    // Display on, off or dimmed.
                    0x8013 => {
                        let setting = unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) };
                        if setting.PowerSetting == DISPLAY_STATE {
                            a.asleep[2] = setting.Data[0] == 0;
                        }
                    }
                    _ => {}
                }
                a.update_state();
            });
            return LRESULT(1);
        }
        WM_ENDSESSION => notes::flush(),
        WM_DESTROY => {
            notes::flush();
            unsafe { PostQuitMessage(0) }
        }
        // Explorer restarted: the tray icon and desktop windows are gone, so start afresh.
        _ if msg == unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) } => {
            notes::flush();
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

/// icon.png is built into the program; falls back to the plain icon if it fails.
fn icon(size: i32) -> Result<HICON> {
    unsafe { CreateIconFromResourceEx(include_bytes!("../icon.png"), true, 0x0003_0000, size, size, LR_DEFAULTCOLOR).or_else(|_| LoadIconW(None, IDI_APPLICATION)) }
}

fn create(class: PCWSTR, ex: WINDOW_EX_STYLE, x: i32, y: i32, w: i32, h: i32) -> Result<HWND> {
    unsafe { CreateWindowExW(ex, class, w!("Notch"), WS_POPUP, x, y, w, h, None, None, None, None) }
}

/// Saves a picture of the island and each widget, for checking without a screen capture.
fn snapshot(folder: &std::path::Path) -> Result<()> {
    let f = Factories::new()?;
    let mut media = Media::new();
    std::thread::sleep(std::time::Duration::from_millis(2000));
    media.refresh(&f);
    let mut stats = Stats::default();
    stats.refresh();
    std::thread::sleep(std::time::Duration::from_millis(500));
    stats.refresh();
    let time = now();
    let mut island = Island::new();
    let mut extras = Extras { clips_on: true, ..Default::default() };
    for text in ["meet at 7 by the station", "https://example.com/a/very/long/link/that/needs/to/be/cut/short?really=yes", "let total = items.iter().sum();", "#1e90ff", "Shopping: eggs, milk, bread", "sixth one"] {
        extras.clips.add(text.into());
    }
    extras.shelf = shelf::Shelf::sample(&f);
    extras.mixer.devices = [("Headphones (WH-1000XM5)", true), ("Speakers (Realtek(R) Audio)", false)]
        .map(|(name, current)| mixer::Device { id: String::new(), name: name.into(), current })
        .into();
    extras.mixer.apps = [("Discord", 0.8, false), ("Spotify", 0.45, false), ("Valorant", 0.6, true), ("System sounds", 1.0, false)]
        .map(|(name, level, muted)| mixer::AppVolume { name: name.into(), level, muted })
        .into();
    let shot = |name: &str, island: &mut Island, extras: &Extras| -> Result<()> {
        island.settle(&media);
        let s = Surface::new(&f, island::WIDTH as i32, island::HEIGHT as i32, 1.0)?;
        s.paint(&f, |p| island.draw(p, &media, extras, &stats, &time, 1.3));
        let _ = s.save_bmp(&folder.join(format!("{name}.bmp")));
        Ok(())
    };
    shot("island-closed", &mut island, &extras)?;
    island.open = true;
    shot("island-open", &mut island, &extras)?;
    extras.online.lyrics_on = true;
    shot("page-no-town", { island.show_page(Page::Weather); &mut island }, &extras)?;
    extras.online.town = Some(online::Town { name: "Paris, France".into(), ..Default::default() });
    let day = |weekday, code, high, low| online::Day { weekday, code, high, low };
    extras.online.weather = Some(online::Weather {
        now: 10.8,
        feels: 5.6,
        wind: 24.6,
        code: 61,
        daylight: true,
        rain: 100.0,
        days: vec![day(5, 80, 10.8, 4.6), day(6, 3, 7.1, 2.9), day(0, 0, 5.3, 0.8), day(1, 71, 1.0, -4.0), day(2, 2, 6.7, 0.6), day(3, 95, 12.6, 6.7)],
    });
    extras.online.at = 12.0;
    extras.online.lyrics = online::Lyrics::Timed(
        ["First made up line", "Another line goes by", "This is the one being sung", "And here is what comes next", "A much longer line that does not fit across the whole island at once", "Nearly the end"]
            .iter()
            .enumerate()
            .map(|(i, l)| (i as f64 * 5.0, l.to_string()))
            .collect(),
    );
    for (name, page, hover) in [
        ("page-weather", Page::Weather, None),
        ("page-lyrics", Page::Lyrics, None),
        ("page-clipboard", Page::Clipboard, Some(island::Hit::Clip(1))),
        ("page-shelf", Page::Shelf, Some(island::Hit::Shelf(1))),
        ("page-sound", Page::Sound, None),
        ("page-timer", Page::Timer, None),
    ] {
        island.show_page(page);
        island.hover = hover;
        shot(name, &mut island, &extras)?;
    }
    island.show_page(Page::Clipboard);
    (island.keys, island.picked) = (true, 2);
    shot("page-keyboard", &mut island, &extras)?;
    island.keys = false;
    let mut config = Config::load(1920, 1.0);
    config.town = "Paris, France|0|0".into();
    let stills = settings::stills(&f, 1.0);
    for section in 0..5 {
        let capturing = (section == 3).then_some(1);
        let view = settings::View { section, capturing, hover: Some(settings::Hit::Section(1)), stills: stills.clone(), ..Default::default() };
        let facts = settings::Facts { config: &config, startup: true, keys_ok: [false, true], accent: 0x0a84ff };
        let s = Surface::new(&f, (settings::W + 2.0 * settings::MARGIN) as i32, (settings::H + 2.0 * settings::MARGIN) as i32, 1.0)?;
        s.paint(&f, |p| settings::draw(p, &view, &facts));
        let _ = s.save_bmp(&folder.join(format!("settings{section}.bmp")));
    }
    island.clock.view = clock::Kind::Focus;
    island.clock.toggle(std::time::Instant::now());
    shot("page-focus", &mut island, &extras)?;
    island.show_page(Page::Shelf);
    island.dropping = true;
    shot("page-dropping", &mut island, &extras)?;
    shot("page-empty", &mut island, &Extras::default())?;
    island.open = false;
    shot("island-timer", &mut island, &extras)?;
    island.say(mixer::Notice { icon: "\u{E7F6}", text: "WH-1000XM5  ·  80%".into() });
    shot("island-notice", &mut island, &extras)?;
    island.volume_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    shot("island-volume", &mut island, &extras)?;
    for (kind, (w, h)) in widgets::SIZES.iter().enumerate() {
        let m = 2.0 * widgets::MARGIN;
        let s = Surface::new(&f, (*w + m) as i32, (*h + m) as i32, 1.0)?;
        s.paint(&f, |p| widgets::draw(p, kind, &media, &stats, &time, "- [x] back up the old version\n- [ ] try the seek bar\n- [ ] test in Valorant", None));
        let _ = s.save_bmp(&folder.join(format!("widget{kind}.bmp")));
    }
    Ok(())
}

fn run() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Needed for dragging files in and out.
        OleInitialize(None)?;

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
            if first.is_none() {
                if let Ok(running) = FindWindowW(w!("NotchMain"), None) {
                    let mut process = 0;
                    GetWindowThreadProcessId(running, Some(&mut process));
                    let _ = AllowSetForegroundWindow(process);
                    let _ = PostMessageW(Some(running), WM_AGAIN, WPARAM(0), LPARAM(0));
                }
            }
            return Ok(());
        }
        audio::start();

        register(w!("NotchMain"), Some(main_proc));
        register(w!("NotchIsland"), Some(island_proc));
        register(w!("NotchWidget"), Some(widget_proc));
        register(w!("NotchWallpaper"), Some(wallpaper::procedure));
        notes::register();
        town::register();
        settings::register(icon(GetSystemMetrics(SM_CXICON)).unwrap_or_default());

        let scale = GetDpiForSystem() as f32 / 96.0;
        let screen = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let f = Factories::new()?;
        let config = Config::load(screen.0, scale);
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
            let area = work_area(screen);
            let (x, y) = (x.clamp(area.left, (area.right - w).max(area.left)), y.clamp(area.top, (area.bottom - h).max(area.top)));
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
            hIcon: icon(GetSystemMetrics(SM_CXSMICON))?,
            ..Default::default()
        };
        for (slot, c) in tray.szTip.iter_mut().zip("Notch".encode_utf16()) {
            *slot = c;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &tray);
        // Hear about lock, screen-off and sleep, so nothing runs unseen.
        let _ = WTSRegisterSessionNotification(main, NOTIFY_FOR_THIS_SESSION);
        let _ = RegisterPowerSettingNotification(HANDLE(main.0), &DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);

        let target: IDropTarget = shelf::Target { tell: |drag| with_app(|a| a.files(drag)).unwrap_or(false), welcome: false.into() }.into();
        if let Err(e) = RegisterDragDrop(island_hwnd, &target) {
            config::log(&format!("dropping files will not work: {e}"));
        }
        let _ = AddClipboardFormatListener(main);

        let mut parts = config.town.split('|');
        let town = match (parts.next(), parts.next().and_then(|v| v.parse().ok()), parts.next().and_then(|v| v.parse().ok())) {
            (Some(name), Some(latitude), Some(longitude)) => Some(online::Town { name: name.into(), latitude, longitude }),
            _ => None,
        };
        let online = online::Online::start(main, WM_ONLINE, town, config.fahrenheit, config.lyrics);
        let extras = Extras { online, clips_on: config.clipboard, shelf: shelf::Shelf::load(&f), mixer: mixer::Mixer::start(main, WM_MIXER), ..Default::default() };
        let media = Media::new();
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
            quiet: false,
            full: false,
            resting: false,
            copy_tried: None,
            playing_copy: None,
            waiting_copy: false,
            asleep: [false; 3],
            covered: false,
            tracking: false,
            hold: Hold::Nothing,
            dragging_out: false,
            extras,
            battery: power::Watch::default(),
            clip_tries: 0,
            widget_hover: None,
            frame_timer: false,
            dance_timer: false,
            started: std::time::Instant::now(),
            keyboard: None,
            back: None,
            keys_live: [None; 2],
            keys_ok: [true; 2],
            settings: None,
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
        app.set_wallpaper(app.config.wallpaper);
        app.update_state();
        SetTimer(Some(main), TICK, 500, None);
        APP.set(Some(app));

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if !town::handles(&message) {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }

        let _ = Shell_NotifyIconW(NIM_DELETE, &tray);
        APP.set(None); // removes the wallpaper window
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        config::log(&format!("stopped: {e}"));
    }
}
