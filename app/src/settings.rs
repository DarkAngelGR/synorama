//! The settings window.
use crate::config::Config;
use crate::draw::*;
use crate::keys::{self, Key};
use crate::library::{self, Library, Link};
use crate::{with_app, App, WM_MOUSE_LEFT};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const MARGIN: f32 = 14.0;
pub const W: f32 = 640.0;
pub const H: f32 = 440.0;
pub const MEDIA: usize = 5;
pub const SECTIONS: [(&str, &str); 6] = [("General", "\u{E713}"), ("Wallpaper", "\u{E771}"), ("Widgets", "\u{ECAA}"), ("Shortcuts", "\u{E765}"), ("Online", "\u{E774}"), ("Movies and TV", "\u{E8B2}")];
const X: f32 = 192.0;
const INNER: f32 = W - X - 20.0;
const ROW: f32 = 50.0;
const TOP: f32 = 62.0;
const TILE: (f32, f32) = (136.0, 76.0);

/// Numbers shared with the tray menu.
pub mod id {
    pub const WALLPAPER: usize = 100;
    pub const VIDEO: usize = 110;
    pub const LOW_FPS: usize = 111;
    pub const WIDGET: usize = 200;
    pub const LOCK: usize = 210;
    pub const RESET: usize = 211;
    pub const STARTUP: usize = 300;
    pub const QUIT: usize = 301;
    pub const GAME_MODE: usize = 302;
    pub const CLIPBOARD: usize = 303;
    pub const ALERTS: usize = 304;
    pub const TOWN: usize = 305;
    pub const LYRICS: usize = 306;
    pub const UNITS: usize = 307;
    pub const SHORTCUTS: usize = 308;
    pub const SETTINGS: usize = 310;
    pub const SERVER: usize = 320;
    pub const QUALITY: usize = 322;
    pub const EPISODES: usize = 324;
    pub const READY: usize = 325;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Close,
    Section(usize),
    Command(usize),
    Key(usize),
}

enum Kind {
    Switch(bool),
    Button(String),
    Tile(u32, bool),
}

struct Item {
    hit: Hit,
    area: Rect,
    label: &'static str,
    note: String,
    kind: Kind,
}

/// What the window shows, apart from the settings themselves.
#[derive(Default)]
pub struct View {
    pub section: usize,
    pub hover: Option<Hit>,
    /// Reached with the Tab key, so it gets an outline.
    pub focus: Option<Hit>,
    /// Waiting for the keys of this shortcut.
    pub capturing: Option<usize>,
    pub problem: &'static str,
    /// Small pictures of the built-in wallpapers.
    pub stills: Vec<Option<IWICBitmapSource>>,
}

pub struct Facts<'a> {
    pub config: &'a Config,
    pub startup: bool,
    /// Windows accepted the shortcut.
    pub keys_ok: [bool; 2],
    pub accent: u32,
    pub library: &'a Library,
}

pub struct Window {
    pub hwnd: HWND,
    surface: Surface,
    pub view: View,
}

fn row(i: usize) -> Rect {
    Rect::new(X, TOP + i as f32 * (ROW + 6.0), INNER, ROW)
}

fn items(view: &View, facts: &Facts) -> Vec<Item> {
    let c = facts.config;
    let mut rows = Vec::new();
    let mut add = |hit: Hit, label: &'static str, note: &str, kind: Kind| rows.push((hit, label, note.to_string(), kind));
    let switch = Kind::Switch;
    let button = |text: &str| Kind::Button(text.into());
    match view.section {
        0 => {
            add(Hit::Command(id::STARTUP), "Start with Windows", "", switch(facts.startup));
            add(Hit::Command(id::GAME_MODE), "Game mode", "Hides the island and pauses the wallpaper", switch(c.game_mode));
            add(Hit::Command(id::ALERTS), "Battery and headphone messages", "Shown on the island for a moment", switch(c.alerts));
            add(Hit::Command(id::CLIPBOARD), "Clipboard history", "Kept in memory only. Turning it off forgets it all", switch(c.clipboard));
        }
        1 => {
            let name = std::path::Path::new(&c.video).file_name().map_or("No video chosen yet".into(), |n| n.to_string_lossy());
            add(Hit::Command(id::VIDEO), "Video file", &name, button("Choose..."));
            add(Hit::Command(id::LOW_FPS), "Lower frame rate", "Half as many frames, for less processor use", switch(c.low_fps));
        }
        2 => {
            for (i, name) in crate::widgets::NAMES.iter().enumerate() {
                add(Hit::Command(id::WIDGET + i), name, "", switch(c.widget_on[i]));
            }
            add(Hit::Command(id::LOCK), "Lock positions", "Widgets can no longer be dragged", switch(c.locked));
            add(Hit::Command(id::RESET), "Starting positions", "Puts every widget back", button("Reset"));
        }
        3 => {
            add(Hit::Command(id::SHORTCUTS), "Keyboard shortcuts", "Always off in games and full screen", switch(c.shortcuts));
            for (i, label) in ["Open the island", "Open clipboard history"].into_iter().enumerate() {
                let waiting = view.capturing == Some(i);
                let note = if waiting && !view.problem.is_empty() {
                    view.problem
                } else if waiting {
                    "Backspace for none, Esc to keep the old one"
                } else if c.shortcuts && c.keys[i].is_some() && !facts.keys_ok[i] {
                    "Another program already uses this one"
                } else {
                    ""
                };
                let text = if waiting { "Press keys...".into() } else { c.keys[i].map_or("None".into(), |k| k.name()) };
                add(Hit::Key(i), label, note, Kind::Button(text));
            }
        }
        MEDIA => {
            let l = facts.library;
            for (i, kind) in ["Movie quality", "Show quality"].into_iter().enumerate() {
                let (server, connected) = (&l.servers[i], matches!(l.links[i], Link::Fine(_)));
                add(Hit::Command(id::SERVER + i), library::NAMES[i], &l.status(i), button(if server.used() { "Change..." } else { "Connect..." }));
                let folder = match &l.links[i] {
                    Link::Fine(c) => c.folder(&server.folder).map(|f| format!("Saved to {f}")).unwrap_or_default(),
                    _ => String::new(),
                };
                add(Hit::Command(id::QUALITY + i), kind, &folder, button(&if connected { l.quality_name(i) } else { "Not connected".into() }));
            }
            add(Hit::Command(id::EPISODES), "Episodes to get", "When you request a show", button(library::EPISODES[l.episodes].1));
            add(Hit::Command(id::READY), "Say when a download is ready", "Checks once a minute, never during games", switch(c.ready));
        }
        _ => {
            add(Hit::Command(id::LYRICS), "Lyrics", "Sends the song's name to lrclib.net when you open them", switch(c.lyrics));
            let town = c.town.split('|').next().unwrap_or("");
            add(Hit::Command(id::TOWN), "Weather", if town.is_empty() { "Off until you choose a town" } else { town }, button("Town..."));
            add(Hit::Command(id::UNITS), "Temperature", "", button(if c.fahrenheit { "°F" } else { "°C" }));
        }
    }
    let mut out = vec![Item { hit: Hit::Close, area: Rect::new(W - 46.0, 14.0, 32.0, 32.0), label: "", note: String::new(), kind: Kind::Switch(false) }];
    for i in 0..SECTIONS.len() {
        out.push(Item { hit: Hit::Section(i), area: Rect::new(12.0, TOP + i as f32 * 40.0, 156.0, 36.0), label: SECTIONS[i].0, note: String::new(), kind: Kind::Switch(false) });
    }
    let mut down = 0.0;
    if view.section == 1 {
        for (i, label) in crate::wallpaper::NAMES.iter().enumerate() {
            let across = (INNER - 3.0 * TILE.0) / 2.0 + TILE.0;
            let area = Rect::new(X + (i % 3) as f32 * across, TOP + (i / 3) as f32 * 108.0, TILE.0, TILE.1);
            out.push(Item { hit: Hit::Command(id::WALLPAPER + i), area, label, note: String::new(), kind: Kind::Tile(i as u32, c.wallpaper as usize == i) });
        }
        down = 222.0;
    }
    for (i, (hit, label, note, kind)) in rows.into_iter().enumerate() {
        let r = row(i);
        out.push(Item { hit, area: Rect { y: r.y + down, ..r }, label, note, kind });
    }
    out
}

pub fn draw(p: &Painter, view: &View, facts: &Facts) {
    let (white, soft, accent) = (rgba(0xffffff, 1.0), rgba(0xffffff, 0.6), rgba(facts.accent, 1.0));
    // Album colours are often pale; a white knob would vanish on those.
    let light = 0.3 * accent.r + 0.59 * accent.g + 0.11 * accent.b > 0.6;
    p.offset(MARGIN, MARGIN);
    let all = Rect::new(0.0, 0.0, W, H);
    p.shadow(all, 20.0, MARGIN as i32 - 3);
    p.gradient(all, 20.0, rgba(0x232328, 1.0), rgba(0x151518, 1.0));
    p.outline(Rect::new(0.5, 0.5, W - 1.0, H - 1.0), 20.0, rgba(0xffffff, 0.13));
    p.round(Rect::new(X - 13.0, 1.0, 1.0, H - 2.0), 0.0, rgba(0xffffff, 0.07));
    p.text("Notch", Rect::new(24.0, 16.0, 130.0, 28.0), 17.0, true, white, Align::Left, TEXT, false);
    p.text(SECTIONS[view.section].0, Rect::new(X + 2.0, 16.0, 300.0, 28.0), 17.0, true, white, Align::Left, TEXT, false);

    for item in items(view, facts) {
        let (r, hot) = (item.area, view.hover == Some(item.hit) || view.focus == Some(item.hit));
        match (item.hit, item.kind) {
            (Hit::Close, _) => {
                if hot {
                    p.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, 15.0, rgba(0xffffff, 0.14));
                }
                p.text("\u{E711}", r, 11.0, false, white, Align::Center, ICONS, false);
            }
            (Hit::Section(i), _) => {
                let on = i == view.section;
                if on || hot {
                    p.round(r, 10.0, rgba(0xffffff, if on { 0.14 } else { 0.06 }));
                }
                p.text(SECTIONS[i].1, Rect::new(r.x + 8.0, r.y, 28.0, r.h), 15.0, false, if on { accent } else { soft }, Align::Center, ICONS, false);
                p.text(item.label, Rect::new(r.x + 44.0, r.y, r.w - 50.0, r.h), 13.5, on, white, Align::Left, TEXT, false);
            }
            (_, Kind::Tile(i, on)) => {
                match view.stills.get(i as usize).and_then(|s| s.as_ref()) {
                    Some(still) => p.art(Some(still), r, 12.0),
                    None => {
                        p.round(r, 12.0, rgba(0xffffff, if hot { 0.12 } else { 0.07 }));
                        let icon = if i == 0 { "\u{E733}" } else { "\u{E714}" };
                        p.text(icon, r, 20.0, false, soft, Align::Center, ICONS, false);
                    }
                }
                if on {
                    p.outline(Rect::new(r.x - 2.5, r.y - 2.5, r.w + 5.0, r.h + 5.0), 14.0, accent);
                    p.outline(Rect::new(r.x - 1.5, r.y - 1.5, r.w + 3.0, r.h + 3.0), 13.0, accent);
                } else if hot {
                    p.outline(r, 12.0, rgba(0xffffff, 0.5));
                }
                p.text(item.label, Rect::new(r.x, r.y + r.h + 4.0, r.w, 20.0), 12.0, on, if on { white } else { soft }, Align::Center, TEXT, false);
            }
            (_, kind) => {
                p.round(r, 12.0, rgba(0xffffff, if hot { 0.09 } else { 0.05 }));
                let wide = r.w - if matches!(kind, Kind::Button(_)) { 190.0 } else { 84.0 };
                if item.note.is_empty() {
                    p.text(item.label, Rect::new(r.x + 16.0, r.y, wide, r.h), 13.5, false, white, Align::Left, TEXT, false);
                } else {
                    p.text(item.label, Rect::new(r.x + 16.0, r.y + 6.0, wide, 20.0), 13.5, false, white, Align::Left, TEXT, false);
                    p.text(&item.note, Rect::new(r.x + 16.0, r.y + 25.0, if matches!(item.hit, Hit::Key(_)) { wide + 8.0 } else { wide }, 18.0), 11.5, false, soft, Align::Left, TEXT, false);
                }
                match kind {
                    Kind::Switch(on) => {
                        let track = Rect::new(r.x + r.w - 56.0, r.y + r.h / 2.0 - 11.0, 40.0, 22.0);
                        p.round(track, 11.0, if on { accent } else { rgba(0xffffff, 0.2) });
                        p.circle(if on { track.x + 29.0 } else { track.x + 11.0 }, track.y + 11.0, 8.0, if on && light { rgba(0x000000, 0.85) } else { white });
                    }
                    Kind::Button(text) => {
                        let waiting = matches!(item.hit, Hit::Key(i) if view.capturing == Some(i));
                        let w = (p.measure(&text, 12.5, true) + 28.0).clamp(64.0, 156.0);
                        let b = Rect::new(r.x + r.w - 16.0 - w, r.y + r.h / 2.0 - 14.0, w, 28.0);
                        p.round(b, 14.0, rgba(0xffffff, if hot { 0.2 } else { 0.12 }));
                        if waiting {
                            p.outline(b, 14.0, accent);
                        }
                        p.text(&text, Rect::new(b.x + 8.0, b.y, b.w - 16.0, b.h), 12.5, true, white, Align::Center, TEXT, false);
                    }
                    Kind::Tile(..) => {}
                }
            }
        }
        if view.focus == Some(item.hit) {
            p.outline(r, 12.0, white);
        }
    }
    if view.section == 3 {
        let y = row(3).y + 6.0;
        for (i, line) in [("Arrow keys", "switch page, or move through a list"), ("Enter or 1 to 5", "pastes into the window you were in"), ("Delete", "forgets the selected text"), ("Space", "plays or pauses, and starts the timer"), ("Esc", "closes the island")].iter().enumerate() {
            let y = y + i as f32 * 23.0;
            p.text(line.0, Rect::new(X + 16.0, y, 110.0, 22.0), 12.0, true, white, Align::Left, TEXT, false);
            p.text(line.1, Rect::new(X + 130.0, y, INNER - 130.0, 22.0), 12.0, false, soft, Align::Left, TEXT, false);
        }
    }
    p.offset(0.0, 0.0);
}

/// One picture of each built-in wallpaper, drawn at the size it is shown.
pub fn stills(f: &Factories, scale: f32) -> Vec<Option<IWICBitmapSource>> {
    let (w, h) = ((TILE.0 * scale).round() as i32, (TILE.1 * scale).round() as i32);
    (0..4)
        .map(|choice| {
            if choice == 0 {
                return None;
            }
            // Drawn larger and averaged down, so the stars stay small.
            const TIMES: i32 = 4;
            let large = crate::scenes::still(choice, w * TIMES, h * TIMES);
            let pixels: Vec<u8> = (0..w * h)
                .flat_map(|i| {
                    let (x, y) = (i % w * TIMES, i / w * TIMES);
                    let mut sum = [0u32; 3];
                    for n in 0..TIMES * TIMES {
                        let p = large[((y + n / TIMES) * w * TIMES + x + n % TIMES) as usize];
                        (0..3).for_each(|c| sum[c] += p >> (8 * c) & 255);
                    }
                    let [b, g, r] = sum.map(|v| (v / (TIMES * TIMES) as u32) as u8);
                    [b, g, r, 255]
                })
                .collect();
            unsafe { f.wic.CreateBitmapFromMemory(w as u32, h as u32, &GUID_WICPixelFormat32bppPBGRA, w as u32 * 4, &pixels).ok()?.cast().ok() }
        })
        .collect()
}

pub fn register(icon: HICON) {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: icon,
            lpszClassName: w!("NotchSettings"),
            ..Default::default()
        };
        RegisterClassW(&class);
    }
}

pub fn window() -> Option<HWND> {
    with_app(|a| a.settings.as_ref().map(|s| s.hwnd)).flatten()
}

pub fn open() {
    unsafe {
        if let Some(h) = window() {
            let _ = ShowWindow(h, SW_RESTORE);
            let _ = SetForegroundWindow(h);
            return;
        }
        let Some((scale, screen)) = with_app(|a| (a.scale, a.screen)) else { return };
        let px = |v: f32| (v * scale).round() as i32;
        let (w, h) = (px(W + 2.0 * MARGIN), px(H + 2.0 * MARGIN));
        let (x, y) = ((screen.0 - w) / 2, (screen.1 - h) / 2);
        let Ok(hwnd) = CreateWindowExW(WS_EX_LAYERED | WS_EX_APPWINDOW, w!("NotchSettings"), w!("Notch settings"), WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX, x, y, w, h, None, None, None, None) else { return };
        let made = with_app(|a| {
            let surface = Surface::new(&a.f, w, h, scale).ok()?;
            a.settings = Some(Window { hwnd, surface, view: View { stills: stills(&a.f, scale), ..Default::default() } });
            a.paint_settings();
            Some(())
        });
        if made.flatten().is_none() {
            let _ = DestroyWindow(hwnd);
            return;
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Opens the window on one of its sections.
pub fn open_at(section: usize) {
    open();
    with_app(|a| a.settings_view(|v| v.section = section));
}

impl App {
    fn facts(&self) -> Facts<'_> {
        Facts { config: &self.config, startup: crate::starts_with_windows(), keys_ok: self.keys_ok, accent: self.media.accent(), library: &self.extras.library }
    }

    pub fn paint_settings(&self) {
        if let Some(s) = &self.settings {
            let facts = self.facts();
            s.surface.paint(&self.f, |p| draw(p, &s.view, &facts));
            s.surface.present(s.hwnd);
        }
    }

    fn settings_hit(&self, lparam: LPARAM) -> Option<Hit> {
        let (x, y) = crate::point(lparam, self.scale);
        let s = self.settings.as_ref()?;
        items(&s.view, &self.facts()).into_iter().find(|i| i.area.contains(x - MARGIN, y - MARGIN)).map(|i| i.hit)
    }

    /// Changes what is shown, then draws it.
    fn settings_view(&mut self, change: impl FnOnce(&mut View)) {
        if let Some(s) = &mut self.settings {
            change(&mut s.view);
            self.sync_keys();
            self.paint_settings();
        }
    }

    /// The keys pressed while a shortcut is being chosen.
    fn capture(&mut self, which: usize, code: u32, mods: u32) {
        let pressed = VIRTUAL_KEY(code as u16);
        if matches!(pressed, VK_SHIFT | VK_CONTROL | VK_MENU | VK_LWIN | VK_RWIN | VK_CAPITAL) {
            return;
        }
        let key = Key { mods, code };
        let chosen = match pressed {
            VK_ESCAPE if mods == 0 => self.config.keys[which],
            VK_BACK | VK_DELETE if mods == 0 => None,
            _ if !key.allowed() => return self.settings_view(|v| v.problem = "Hold two of Ctrl, Alt and Shift with it"),
            _ if self.config.keys[1 - which] == Some(key) => return self.settings_view(|v| v.problem = "That is the other shortcut already"),
            _ => Some(key),
        };
        self.config.keys[which] = chosen;
        self.config.save();
        self.settings_view(|v| (v.capturing, v.problem) = (None, ""));
    }
}

/// Carries out a click. Runs while the app is free, because some commands open other windows.
fn act(hwnd: HWND, hit: Hit) {
    match hit {
        Hit::Close => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        Hit::Section(i) => {
            with_app(|a| a.settings_view(|v| (v.section, v.capturing, v.problem) = (i, None, "")));
        }
        Hit::Key(i) => {
            with_app(|a| a.settings_view(|v| (v.capturing, v.problem) = (if v.capturing == Some(i) { None } else { Some(i) }, "")));
        }
        Hit::Command(id) => {
            with_app(|a| a.settings_view(|v| (v.capturing, v.problem) = (None, "")));
            crate::command(hwnd, id);
            with_app(|a| a.paint_settings());
        }
    }
}

extern "system" fn procedure(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // Anything that is not a control moves the window.
        WM_NCHITTEST => {
            let mut p = POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: ((lparam.0 >> 16) & 0xffff) as i16 as i32 };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut p);
            }
            let inside = LPARAM(((p.y as u16 as isize) << 16) | p.x as u16 as isize);
            let control = with_app(|a| a.settings_hit(inside).is_some()).unwrap_or(true);
            return LRESULT(if control { HTCLIENT } else { HTCAPTION } as isize);
        }
        WM_NCLBUTTONDBLCLK => {}
        WM_MOUSEMOVE => {
            with_app(|a| {
                let hover = a.settings_hit(lparam);
                if a.settings.as_ref().is_some_and(|s| s.view.hover != hover) {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    a.settings_view(|v| v.hover = hover);
                }
            });
        }
        WM_MOUSE_LEFT => {
            with_app(|a| a.settings_view(|v| v.hover = None));
        }
        WM_LBUTTONDOWN => {
            let hit = with_app(|a| {
                a.settings_view(|v| v.focus = None);
                a.settings_hit(lparam)
            });
            if let Some(hit) = hit.flatten() {
                act(hwnd, hit);
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let code = wparam.0 as u32;
            let Some(view) = with_app(|a| a.settings.as_ref().map(|s| (s.view.capturing, s.view.focus, s.view.section))).flatten() else { return LRESULT(0) };
            if let Some(which) = view.0 {
                with_app(|a| a.capture(which, code, keys::held()));
                return LRESULT(0);
            }
            if msg == WM_SYSKEYDOWN {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            match VIRTUAL_KEY(code as u16) {
                VK_ESCAPE => act(hwnd, Hit::Close),
                VK_RETURN | VK_SPACE => {
                    // Holding the key down must not flip a switch over and over.
                    if let Some(hit) = view.1.filter(|_| lparam.0 & (1 << 30) == 0) {
                        act(hwnd, hit);
                    }
                }
                VK_UP | VK_DOWN => {
                    let n = SECTIONS.len();
                    act(hwnd, Hit::Section((view.2 + if code == VK_DOWN.0 as u32 { 1 } else { n - 1 }) % n));
                }
                VK_TAB => {
                    let back = keys::held() & 4 != 0;
                    with_app(|a| {
                        let Some(s) = &a.settings else { return };
                        // The controls first, the close button last.
                        let mut hits: Vec<Hit> = items(&s.view, &a.facts()).iter().map(|i| i.hit).collect();
                        hits.rotate_left(1 + SECTIONS.len());
                        let n = hits.len();
                        let next = match s.view.focus.and_then(|f| hits.iter().position(|h| *h == f)) {
                            Some(at) => (at + if back { n - 1 } else { 1 }) % n,
                            None => 0,
                        };
                        let next = hits[next];
                        a.settings_view(|v| v.focus = Some(next));
                    });
                }
                _ => {}
            }
        }
        // Windows would beep at Alt and a letter while a shortcut is being chosen.
        WM_SYSCHAR => {}
        WM_ACTIVATE if wparam.0 & 0xffff == 0 => {
            with_app(|a| a.settings_view(|v| (v.capturing, v.problem) = (None, "")));
        }
        WM_DESTROY => {
            with_app(|a| {
                a.settings = None;
                a.sync_keys();
            });
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_fit_and_do_not_overlap() {
        let config = Config::load(1920, 1.0);
        let facts = Facts { config: &config, startup: false, keys_ok: [true, false], accent: 0xffffff, library: &Library::sample() };
        let mut seen = Vec::new();
        for section in 0..SECTIONS.len() {
            let all = items(&View { section, ..Default::default() }, &facts);
            for (i, a) in all.iter().enumerate() {
                let r = a.area;
                assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= W - 12.0 && r.y + r.h <= H - 12.0, "{:?} sticks out of section {section}", a.hit);
                for b in &all[i + 1..] {
                    let o = b.area;
                    assert!(r.x + r.w <= o.x || o.x + o.w <= r.x || r.y + r.h <= o.y || o.y + o.h <= r.y, "{:?} overlaps {:?}", a.hit, b.hit);
                }
                if let Hit::Command(id) = a.hit {
                    assert!(!seen.contains(&id), "{id} is there twice");
                    seen.push(id);
                }
            }
        }
        // Everything the old tray menu could do is still reachable.
        for id in [100, 101, 102, 103, 104, 110, 111, 200, 201, 202, 203, 210, 211, 300, 302, 303, 304, 305, 306, 307, 308, 320, 321, 322, 323, 324, 325] {
            assert!(seen.contains(&id), "{id} is missing");
        }
    }
}
