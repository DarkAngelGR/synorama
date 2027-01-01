//! The settings window.
use crate::config::Config;
use crate::draw::*;
use crate::engine::{self, Browser};
use crate::keys::{self, Key};
use crate::library::{self, Library, Link};
use crate::install;
use crate::scenes::Palette;
use crate::taskbar;
use crate::themes::{self, Theme, THEMES};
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
const LOOK: usize = 1;
pub const WALLPAPER: usize = 2;
pub const TASKBAR: usize = 4;
pub const SHORTCUTS: usize = 5;
pub const MEDIA: usize = 7;
pub const SECTIONS: [(&str, &str); 8] = [("General", "\u{E713}"), ("Look", "\u{E790}"), ("Wallpaper", "\u{E771}"), ("Widgets", "\u{ECAA}"), ("Taskbar", "\u{E90E}"), ("Shortcuts", "\u{E765}"), ("Online", "\u{E774}"), ("Movies and TV", "\u{E8B2}")];
const X: f32 = 192.0;
const INNER: f32 = W - X - 20.0;
const ROW: f32 = 50.0;
const TOP: f32 = 62.0;
const TILE: (f32, f32) = (136.0, 76.0);
/// Wallpaper Engine's wallpapers.
const SWATCH: (f32, f32) = (76.0, 42.0);
const SMALL: (f32, f32) = (98.0, 74.0);
const ACROSS: usize = 4;
const DOWN: usize = 3;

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
    pub const ENGINE: usize = 105;
    pub const ENGINE_OPEN: usize = 112;
    pub const TASKBAR: usize = 400;
    pub const HIDE: usize = 410;
    pub const FADE: usize = 411;
    pub const UNDO: usize = 412;
    pub const ONLY_DESKTOP: usize = 413;
    pub const BLUR: usize = 414;
    pub const COLOUR: usize = 415;
    pub const THEME: usize = 530;
    pub const ACCENT: usize = 501;
    pub const SIZE: usize = 502;
    pub const PAINT: usize = 503;
    pub const PAINT_BAR: usize = 504;
    pub const CALENDAR: usize = 510;
    pub const REMIND: usize = 511;
    pub const UPDATES: usize = 520;
    pub const VERSION: usize = 521;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Close,
    Back,
    Project(usize),
    Section(usize),
    Command(usize),
    Key(usize),
    /// A switch on the welcome page.
    Choice(usize),
    Start,
}

enum Kind {
    Switch(bool),
    Button(String),
    Tile(u32, bool),
    /// A theme. True if it is the one in use.
    Theme(usize, bool),
    /// One of Wallpaper Engine's. True if it is showing.
    Small(bool),
}

struct Item {
    hit: Hit,
    area: Rect,
    label: String,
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
    /// Open while choosing one of Wallpaper Engine's wallpapers.
    pub browser: Option<Browser>,
    /// The very first page, instead of the sections.
    pub welcome: Option<Welcome>,
}

/// What the first page asks.
#[derive(Clone)]
pub struct Welcome {
    /// Not offered when this is the installed copy already.
    pub can_install: bool,
    /// Install, start with Windows, lyrics, clipboard history, new versions.
    pub on: [bool; 5],
}

impl Default for Welcome {
    fn default() -> Welcome {
        Welcome { can_install: true, on: [true; 5] }
    }
}

const QUESTIONS: [(&str, &str); 5] = [
    ("Install Synorama", "Adds it to the Start menu and to Windows' list of apps. No admin rights needed"),
    ("Start with Windows", "So the island is there when you sign in"),
    ("Lyrics", "Sends the song's name to lrclib.net when you open them"),
    ("Clipboard history", "Keeps text you copy in memory until you quit. Never saved, never sent"),
    ("Tell me about new versions", "Asks GitHub once a day. Nothing is installed by itself"),
];
/// The same ready-made colours as the taskbar, but the first one is the song's.
pub fn accent_name(saved: &str) -> String {
    if saved.is_empty() { "Album cover".into() } else { taskbar::colour_name(saved) }
}

pub struct Facts<'a> {
    pub config: &'a Config,
    pub startup: bool,
    /// Windows accepted the shortcut.
    pub keys_ok: [bool; 2],
    pub accent: u32,
    pub library: &'a Library,
    /// The number of a newer version, and how the last look for one went.
    pub newer: Option<&'a str>,
    pub looked: &'static str,
    /// This is the installed copy.
    pub installed: bool,
    /// What is wrong with the calendar.
    pub calendar: &'static str,
}

pub struct Window {
    pub hwnd: HWND,
    surface: Surface,
    pub view: View,
}

fn row(i: usize) -> Rect {
    Rect::new(X, TOP + i as f32 * (ROW + 6.0), INNER, ROW)
}

fn welcome_items(w: &Welcome) -> Vec<Item> {
    let close = Item { hit: Hit::Close, area: Rect::new(W - 46.0, 14.0, 32.0, 32.0), label: String::new(), note: String::new(), kind: Kind::Switch(false) };
    let mut out = vec![close];
    let first = usize::from(!w.can_install);
    for (slot, i) in (first..QUESTIONS.len()).enumerate() {
        let (label, note) = QUESTIONS[i];
        out.push(Item { hit: Hit::Choice(i), area: Rect::new(24.0, 86.0 + slot as f32 * 56.0, W - 48.0, 50.0), label: label.into(), note: note.into(), kind: Kind::Switch(w.on[i]) });
    }
    let text = if w.can_install && w.on[0] { "Install and start" } else { "Start" };
    out.push(Item { hit: Hit::Start, area: Rect::new(W - 184.0, 380.0, 160.0, 38.0), label: text.into(), note: String::new(), kind: Kind::Switch(true) });
    out
}

fn items(view: &View, facts: &Facts) -> Vec<Item> {
    if let Some(w) = &view.welcome {
        return welcome_items(w);
    }
    let c = facts.config;
    let browser = view.browser.as_ref().filter(|_| view.section == WALLPAPER);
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
            add(Hit::Command(id::UPDATES), "Tell me about new versions", "Asks GitHub once a day. Nothing is installed by itself", switch(c.updates));
            let (note, text) = match facts.newer {
                Some(v) => (format!("Version {v} is ready"), "Get it..."),
                None if !facts.installed => ("Runs from where you saved it".into(), "Install..."),
                None => (facts.looked.to_string(), "Check now"),
            };
            add(Hit::Command(id::VERSION), concat!("Synorama ", env!("CARGO_PKG_VERSION")), &note, button(text));
        }
        WALLPAPER if browser.is_some() => {}
        WALLPAPER => {
            let name = std::path::Path::new(&c.video).file_name().map_or("No video chosen yet".into(), |n| n.to_string_lossy());
            add(Hit::Command(id::VIDEO), "Video file", &name, button("Choose..."));
            add(Hit::Command(id::LOW_FPS), "Lower frame rate", "Half as many frames, for less processor use", switch(c.low_fps));
        }
        LOOK => {
            add(Hit::Command(id::ACCENT), "Island colors", "", button(&accent_name(&c.accent)));
            add(Hit::Command(id::SIZE), "Island size", "", button(crate::config::ISLAND[c.size.min(2)].0));
            add(Hit::Command(id::PAINT), "Color wallpapers", "", switch(c.paint));
            add(Hit::Command(id::PAINT_BAR), "Color the taskbar", "", switch(c.colour == "theme"));
        }
        3 => {
            for (i, name) in crate::widgets::NAMES.iter().enumerate() {
                add(Hit::Command(id::WIDGET + i), name, "", switch(c.widget_on[i]));
            }
            add(Hit::Command(id::LOCK), "Lock positions", "Widgets can no longer be dragged", switch(c.locked));
            add(Hit::Command(id::RESET), "Starting positions", "Puts every widget back", button("Reset"));
        }
        TASKBAR => {
            for (i, s) in taskbar::SETTINGS.iter().enumerate() {
                let kind = if s.options.is_empty() { switch(taskbar::get(i) == 1) } else { button(taskbar::option_name(i)) };
                add(Hit::Command(id::TASKBAR + i), s.label, "", kind);
            }
            add(Hit::Command(id::FADE), "See-through", "", button(taskbar::FADES[c.fade.min(3)].0));
            add(Hit::Command(id::COLOUR), "Color", "", button(&taskbar::colour_name(&c.colour)));
            add(Hit::Command(id::HIDE), "Hide when unused", "", switch(taskbar::hides()));
            add(Hit::Command(id::BLUR), "Blur", "", switch(c.blur));
            add(Hit::Command(id::ONLY_DESKTOP), "Solid over apps", "", switch(c.fade_desktop));
            add(Hit::Command(id::UNDO), "All changes", "", button("Undo"));
        }
        SHORTCUTS => {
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
            let note = match (c.calendar.is_empty(), facts.calendar) {
                (true, _) => "Google, Outlook, iCloud or any .ics link",
                (false, "") => "Connected. Read again every half hour",
                (false, why) => why,
            };
            add(Hit::Command(id::CALENDAR), "Calendar", note, button(if c.calendar.is_empty() { "Add..." } else { "Change..." }));
            add(Hit::Command(id::REMIND), "Say when an event is near", "Ten minutes before, never during games", switch(c.remind));
        }
    }
    let mut out = vec![Item { hit: Hit::Close, area: Rect::new(W - 46.0, 14.0, 32.0, 32.0), label: String::new(), note: String::new(), kind: Kind::Switch(false) }];
    for i in 0..SECTIONS.len() {
        out.push(Item { hit: Hit::Section(i), area: Rect::new(12.0, TOP + i as f32 * 40.0, 156.0, 36.0), label: SECTIONS[i].0.into(), note: String::new(), kind: Kind::Switch(false) });
    }
    if let Some(b) = browser {
        out.push(Item { hit: Hit::Back, area: Rect::new(X - 4.0, 14.0, 32.0, 32.0), label: String::new(), note: String::new(), kind: Kind::Switch(false) });
        for (i, project) in b.projects.iter().flatten().enumerate().skip(b.scroll * ACROSS).take(ACROSS * DOWN) {
            let at = i - b.scroll * ACROSS;
            let area = Rect::new(X + (at % ACROSS) as f32 * (INNER - SMALL.0) / (ACROSS - 1) as f32, TOP + (at / ACROSS) as f32 * 102.0, SMALL.0, SMALL.1);
            let on = match c.wallpaper {
                4 => project.path.as_os_str() == c.video.as_str(),
                5 => project.path.as_os_str() == c.engine.as_str(),
                _ => false,
            };
            out.push(Item { hit: Hit::Project(i), area, label: project.title.clone(), note: String::new(), kind: Kind::Small(on) });
        }
        let note = if !view.problem.is_empty() {
            view.problem
        } else if b.missing {
            "Not found on this PC. It is sold on Steam"
        } else if !b.ready {
            "Open it once to finish setting it up"
        } else {
            "Scenes need it running. Videos play without it"
        };
        out.push(Item { hit: Hit::Command(id::ENGINE_OPEN), area: Rect::new(X, 376.0, INNER, ROW), label: "Wallpaper Engine".into(), note: note.into(), kind: button(if b.missing { "Steam..." } else { "Open..." }) });
        return out;
    }
    if view.section == TASKBAR {
        // Two columns: what has a choice on the left, switches on the right.
        let w = (INNER - 8.0) / 2.0;
        let (mut left, mut right) = (0, 0);
        for (hit, label, note, kind) in rows {
            if hit == Hit::Command(id::TASKBAR) && !taskbar::can_move() {
                continue;
            }
            let side = matches!(kind, Kind::Switch(_)) || hit == Hit::Command(id::UNDO);
            let n = if side { &mut right } else { &mut left };
            out.push(Item { hit, area: Rect::new(if side { X + w + 8.0 } else { X }, TOP + *n as f32 * 47.0, w, 42.0), label: label.into(), note, kind });
            *n += 1;
        }
        return out;
    }
    if view.section == LOOK {
        for (i, t) in THEMES.iter().enumerate() {
            let area = Rect::new(X + (i % 5) as f32 * (INNER - SWATCH.0) / 4.0, TOP + (i / 5) as f32 * 64.0, SWATCH.0, SWATCH.1);
            out.push(Item { hit: Hit::Command(id::THEME + i), area, label: t.name.into(), note: String::new(), kind: Kind::Theme(i, c.theme == i) });
        }
        // Two long rows, then the two switches side by side.
        let half = (INNER - 8.0) / 2.0;
        for (i, (hit, label, note, kind)) in rows.into_iter().enumerate() {
            let (x, w) = [(X, INNER), (X, INNER), (X, half), (X + half + 8.0, half)][i];
            out.push(Item { hit, area: Rect::new(x, TOP + 198.0 + i.min(2) as f32 * 47.0, w, 42.0), label: label.into(), note, kind });
        }
        return out;
    }
    let mut down = 0.0;
    if view.section == WALLPAPER {
        for (i, label) in crate::wallpaper::NAMES.iter().enumerate() {
            let across = (INNER - 3.0 * TILE.0) / 2.0 + TILE.0;
            let area = Rect::new(X + (i % 3) as f32 * across, TOP + (i / 3) as f32 * 108.0, TILE.0, TILE.1);
            out.push(Item { hit: Hit::Command(id::WALLPAPER + i), area, label: label.to_string(), note: String::new(), kind: Kind::Tile(i as u32, c.wallpaper as usize == i) });
        }
        down = 222.0;
    }
    for (i, (hit, label, note, kind)) in rows.into_iter().enumerate() {
        let r = row(i);
        out.push(Item { hit, area: Rect { y: r.y + down, ..r }, label: label.into(), note, kind });
    }
    out
}

pub fn draw(p: &Painter, view: &View, facts: &Facts) {
    let (white, soft, accent) = (rgba(0xffffff, 1.0), rgba(0xffffff, 0.6), rgba(facts.accent, 1.0));
    p.offset(MARGIN, MARGIN);
    let all = Rect::new(0.0, 0.0, W, H);
    p.shadow(all, 20.0, MARGIN as i32 - 3);
    p.gradient(all, 20.0, rgba(themes::now().window[0], 1.0), rgba(themes::now().window[1], 1.0));
    p.outline(Rect::new(0.5, 0.5, W - 1.0, H - 1.0), 20.0, rgba(0xffffff, 0.13));
    if view.welcome.is_some() {
        p.text("Welcome to Synorama", Rect::new(26.0, 18.0, 400.0, 30.0), 20.0, true, white, Align::Left, TEXT, false);
        p.text("Choose what you would like. Everything can be changed later in the settings.", Rect::new(26.0, 48.0, W - 60.0, 22.0), 12.5, false, soft, Align::Left, TEXT, false);
        p.text("Point at the top of the screen to open the island.", Rect::new(26.0, 380.0, 340.0, 38.0), 12.0, false, soft, Align::Left, TEXT, false);
    } else {
        p.round(Rect::new(X - 13.0, 1.0, 1.0, H - 2.0), 0.0, rgba(0xffffff, 0.07));
        p.text("Synorama", Rect::new(24.0, 16.0, 130.0, 28.0), 17.0, true, white, Align::Left, TEXT, false);
    }
    let browser = view.browser.as_ref().filter(|_| view.section == WALLPAPER);
    let (title, indent) = if browser.is_some() { ("Wallpaper Engine", 32.0) } else { (SECTIONS[view.section].0, 2.0) };
    if view.welcome.is_none() {
        p.text(title, Rect::new(X + indent, 16.0, 300.0, 28.0), 17.0, true, white, Align::Left, TEXT, false);
    }

    for item in items(view, facts) {
        let (r, hot) = (item.area, view.hover == Some(item.hit) || view.focus == Some(item.hit));
        match (item.hit, item.kind) {
            (Hit::Close | Hit::Back, _) => {
                if hot {
                    p.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, 15.0, rgba(0xffffff, 0.14));
                }
                p.text(if item.hit == Hit::Back { "\u{E72B}" } else { "\u{E711}" }, r, 11.0, false, white, Align::Center, ICONS, false);
            }
            (Hit::Start, _) => {
                p.round(r, r.h / 2.0, accent);
                if hot {
                    p.round(r, r.h / 2.0, rgba(ALWAYS_WHITE, 0.15));
                }
                p.text(&item.label, r, 13.5, true, self::on(accent), Align::Center, TEXT, false);
            }
            (Hit::Section(i), _) => {
                let on = i == view.section;
                if on || hot {
                    p.round(r, 10.0, rgba(0xffffff, if on { 0.14 } else { 0.06 }));
                }
                p.text(SECTIONS[i].1, Rect::new(r.x + 8.0, r.y, 28.0, r.h), 15.0, false, if on { accent } else { soft }, Align::Center, ICONS, false);
                p.text(&item.label, Rect::new(r.x + 44.0, r.y, r.w - 50.0, r.h), 13.5, on, white, Align::Left, TEXT, false);
            }
            (_, Kind::Tile(i, on)) => {
                match view.stills.get(i as usize).and_then(|s| s.as_ref()) {
                    Some(still) => p.art(Some(still), r, 12.0),
                    None => {
                        p.round(r, 12.0, rgba(0xffffff, if hot { 0.12 } else { 0.07 }));
                        let icon = ["\u{E733}", "\u{E714}", "\u{E8B9}"][(i as usize).saturating_sub(3).min(2)];
                        p.text(icon, r, 20.0, false, soft, Align::Center, ICONS, false);
                    }
                }
                if on {
                    p.outline(Rect::new(r.x - 2.5, r.y - 2.5, r.w + 5.0, r.h + 5.0), 14.0, accent);
                    p.outline(Rect::new(r.x - 1.5, r.y - 1.5, r.w + 3.0, r.h + 3.0), 13.0, accent);
                } else if hot {
                    p.outline(r, 12.0, rgba(0xffffff, 0.5));
                }
                p.text(&item.label, Rect::new(r.x, r.y + r.h + 4.0, r.w, 20.0), 12.0, on, if on { white } else { soft }, Align::Center, TEXT, false);
            }
            (_, Kind::Theme(i, on)) => {
                swatch(p, r, i);
                if on {
                    p.outline(Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0), 12.0, accent);
                    p.outline(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 11.0, accent);
                } else {
                    p.outline(r, 10.0, rgba(0xffffff, if hot { 0.5 } else { 0.16 }));
                }
                p.text(&item.label, Rect::new(r.x - 6.0, r.y + r.h + 2.0, r.w + 12.0, 17.0), 11.0, on, if on || hot { white } else { soft }, Align::Center, TEXT, false);
            }
            (Hit::Project(i), Kind::Small(on)) => {
                match browser.and_then(|b| b.pictures.get(&i)) {
                    Some(picture) => p.art(Some(picture), r, 10.0),
                    None => {
                        p.round(r, 10.0, rgba(0xffffff, 0.07));
                        p.text("\u{E8B9}", r, 16.0, false, soft, Align::Center, ICONS, false);
                    }
                }
                if on {
                    p.outline(Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0), 12.0, accent);
                    p.outline(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 11.0, accent);
                } else if hot {
                    p.outline(r, 10.0, rgba(0xffffff, 0.5));
                }
                p.text(&item.label, Rect::new(r.x, r.y + r.h + 2.0, r.w, 18.0), 11.0, on, if on || hot { white } else { soft }, Align::Center, TEXT, false);
            }
            (_, kind) => {
                p.round(r, 12.0, rgba(0xffffff, if hot { 0.09 } else { 0.05 }));
                let narrow = r.w < 300.0;
                let wide = r.w - if let Hit::Choice(_) = item.hit { 84.0 } else if !matches!(kind, Kind::Button(_)) { 84.0 } else if narrow { 128.0 } else { 190.0 };
                if item.note.is_empty() {
                    p.text(&item.label, Rect::new(r.x + 16.0, r.y, wide, r.h), 13.5, false, white, Align::Left, TEXT, false);
                } else {
                    p.text(&item.label, Rect::new(r.x + 16.0, r.y + 6.0, wide, 20.0), 13.5, false, white, Align::Left, TEXT, false);
                    p.text(&item.note, Rect::new(r.x + 16.0, r.y + 25.0, if matches!(item.hit, Hit::Key(_)) { wide + 8.0 } else { wide }, 18.0), 11.5, false, soft, Align::Left, TEXT, false);
                }
                match kind {
                    Kind::Switch(on) => {
                        let track = Rect::new(r.x + r.w - 56.0, r.y + r.h / 2.0 - 11.0, 40.0, 22.0);
                        p.round(track, 11.0, if on { accent } else { rgba(0xffffff, 0.2) });
                        p.circle(if on { track.x + 29.0 } else { track.x + 11.0 }, track.y + 11.0, 8.0, if on { self::on(accent) } else { rgba(ALWAYS_WHITE, 1.0) });
                    }
                    Kind::Button(text) => {
                        let waiting = matches!(item.hit, Hit::Key(i) if view.capturing == Some(i));
                        let w = (p.measure(&text, 12.5, true) + 28.0).clamp(64.0, if narrow { 100.0 } else { 156.0 });
                        let edge = if narrow { 10.0 } else { 16.0 };
                        let b = Rect::new(r.x + r.w - edge - w, r.y + r.h / 2.0 - 14.0, w, 28.0);
                        p.round(b, 14.0, rgba(0xffffff, if hot { 0.2 } else { 0.12 }));
                        if waiting {
                            p.outline(b, 14.0, accent);
                        }
                        p.text(&text, Rect::new(b.x + 8.0, b.y, b.w - 16.0, b.h), 12.5, true, white, Align::Center, TEXT, false);
                    }
                    Kind::Tile(..) | Kind::Small(_) | Kind::Theme(..) => {}
                }
            }
        }
        if view.focus == Some(item.hit) {
            p.outline(r, 12.0, white);
        }
    }
    if let Some(b) = browser {
        let rows = b.projects.as_ref().map_or(0, |v| v.len().div_ceil(ACROSS));
        let message = match &b.projects {
            None => "Looking for wallpapers...",
            Some(v) if v.is_empty() && b.missing => "Wallpaper Engine is not installed",
            Some(v) if v.is_empty() => "No wallpapers yet",
            _ => "",
        };
        p.text(message, Rect::new(X, TOP, INNER, 290.0), 13.5, false, soft, Align::Center, TEXT, false);
        if rows > DOWN {
            let (track, h) = (298.0, 298.0 * DOWN as f32 / rows as f32);
            p.round(Rect::new(W - 13.0, TOP + (track - h) * b.scroll as f32 / (rows - DOWN) as f32, 4.0, h), 2.0, rgba(0xffffff, 0.25));
        }
    }
    if view.section == LOOK {
        let line = if c_see_through(facts.config) { "Wallpapers: the built-in ones. See-through sets how strong the taskbar is." } else { "Wallpapers: only the built-in ones, not videos or Wallpaper Engine." };
        p.text(line, Rect::new(X + 2.0, TOP + 340.0, INNER, 18.0), 11.5, false, soft, Align::Left, TEXT, false);
    }
    if view.section == TASKBAR {
        for (i, line) in ["See-through also sets how strong the color is.", "Solid over apps: the normal look while a window is maximized."].iter().enumerate() {
            p.text(line, Rect::new(X + 2.0, TOP + 330.0 + i as f32 * 19.0, INNER, 18.0), 11.5, false, soft, Align::Left, TEXT, false);
        }
    }
    if view.section == SHORTCUTS {
        let y = row(3).y + 6.0;
        for (i, line) in [("Arrow keys", "switch page, or move through a list"), ("Enter or 1 to 5", "pastes into the window you were in"), ("Delete", "forgets the selected text"), ("Space", "plays or pauses, and starts the timer"), ("Esc", "closes the island")].iter().enumerate() {
            let y = y + i as f32 * 23.0;
            p.text(line.0, Rect::new(X + 16.0, y, 110.0, 22.0), 12.0, true, white, Align::Left, TEXT, false);
            p.text(line.1, Rect::new(X + 130.0, y, INNER - 130.0, 22.0), 12.0, false, soft, Align::Left, TEXT, false);
        }
    }
    p.offset(0.0, 0.0);
}

fn c_see_through(c: &Config) -> bool {
    c.colour == "theme" && c.fade > 0
}

/// A small desktop in the colours of a theme: an island with its music bars, and a card.
fn swatch(p: &Painter, r: Rect, i: usize) {
    let part = |t: &Theme, flat: bool| {
        // The painter would give white and grey the colours of the theme in use, so these avoid them.
        let solid = |c: u32| rgba(if c == 0xffffff { ALWAYS_WHITE } else if c == 0x8e8e93 { 0x8e8e94 } else { c }, 1.0);
        match &t.scene {
            Some(s) if !flat => p.gradient(r, 10.0, rgba(s.waves[3], 1.0), rgba(s.waves[1], 1.0)),
            _ => p.gradient(r, 10.0, rgba(t.card[0], 1.0), rgba(t.card[1], 1.0)),
        }
        let pill = Rect::new(r.x + 19.0, r.y + 5.0, 38.0, 11.0);
        p.round(pill, 5.5, solid(t.pill));
        p.round(Rect::new(pill.x + 6.0, pill.y + 4.5, 13.0, 2.0), 1.0, solid(t.text));
        for (n, h) in [5.0, 3.0, 6.0].into_iter().enumerate() {
            p.round(Rect::new(pill.x + 25.0 + n as f32 * 3.0, pill.y + 5.5 - h / 2.0, 2.0, h), 1.0, solid(t.accent));
        }
        let card = Rect::new(r.x + 8.0, r.y + 21.0, r.w - 16.0, 15.0);
        p.round(card, 5.0, solid(t.window[1]));
        p.round(Rect::new(card.x + 6.0, card.y + 4.0, 24.0, 2.5), 1.2, solid(t.text));
        p.round(Rect::new(card.x + 6.0, card.y + 8.5, 15.0, 2.5), 1.2, solid(t.soft));
        p.circle(card.x + card.w - 9.0, card.y + 7.5, 4.0, solid(t.accent));
    };
    if i != themes::AS_WINDOWS {
        return part(&THEMES[i], false);
    }
    // Half of each.
    for (side, t) in [&THEMES[1], &THEMES[0]].into_iter().enumerate() {
        p.clip(Rect::new(r.x + side as f32 * r.w / 2.0, r.y, r.w / 2.0, r.h));
        part(t, true);
        p.unclip();
    }
}

/// One picture of each built-in wallpaper, drawn at the size it is shown.
pub fn stills(f: &Factories, scale: f32, palette: &'static Palette) -> Vec<Option<IWICBitmapSource>> {
    let (w, h) = ((TILE.0 * scale).round() as i32, (TILE.1 * scale).round() as i32);
    (0..4)
        .map(|choice| {
            if choice == 0 {
                return None;
            }
            // Drawn larger and averaged down, so the stars stay small.
            const TIMES: i32 = 4;
            let large = crate::scenes::still(choice, w * TIMES, h * TIMES, palette);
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
            lpszClassName: w!("SynoramaSettings"),
            ..Default::default()
        };
        RegisterClassW(&class);
    }
}

pub fn window() -> Option<HWND> {
    with_app(|a| a.settings.as_ref().map(|s| s.hwnd)).flatten()
}

/// The first page. It asks before anything is sent or remembered.
pub fn welcome() {
    open();
    with_app(|a| a.settings_view(|v| v.welcome = Some(Welcome { can_install: !install::is_this(), ..Default::default() })));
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
        let Ok(hwnd) = CreateWindowExW(WS_EX_LAYERED | WS_EX_APPWINDOW, w!("SynoramaSettings"), w!("Synorama settings"), WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX, x, y, w, h, None, None, None, None) else { return };
        let made = with_app(|a| {
            let surface = Surface::new(&a.f, w, h, scale).ok()?;
            a.settings = Some(Window { hwnd, surface, view: View { stills: stills(&a.f, scale, a.palette()), ..Default::default() } });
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

/// Opens the list of Wallpaper Engine's wallpapers.
pub fn browse() {
    open_at(WALLPAPER);
    with_app(|a| {
        let scale = a.scale;
        if let Some(hwnd) = a.settings.as_ref().map(|s| s.hwnd) {
            let size = ((SMALL.0 * scale).round() as u32, (SMALL.1 * scale).round() as u32);
            a.settings_view(|v| v.browser = Some(Browser::open(hwnd, size)));
        }
    });
}

/// Opens the window on one of its sections.
pub fn open_at(section: usize) {
    open();
    with_app(|a| a.settings_view(|v| (v.section, v.browser) = (section, None)));
}

impl App {
    fn facts(&self) -> Facts<'_> {
        Facts { config: &self.config, startup: crate::starts_with_windows(), keys_ok: self.keys_ok, accent: self.media.accent(), library: &self.extras.library, newer: self.extras.online.newer.as_deref(), looked: self.extras.online.looked, installed: self.installed, calendar: self.extras.online.agenda.trouble }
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

    /// Moves through Wallpaper Engine's wallpapers, and asks for the pictures now in view.
    fn scroll_projects(&mut self, rows: isize) {
        self.settings_view(|v| {
            let Some(b) = &mut v.browser else { return };
            let count = b.projects.as_ref().map_or(0, |p| p.len());
            let furthest = count.div_ceil(ACROSS).saturating_sub(DOWN);
            b.scroll = b.scroll.saturating_add_signed(rows).min(furthest);
            // One screen ahead as well, so scrolling looks smooth.
            let first = b.scroll * ACROSS;
            b.want(first..(first + 2 * ACROSS * DOWN).min(count));
        });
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
    let asked = with_app(|a| a.settings.as_ref().and_then(|s| s.view.welcome.clone())).flatten();
    match hit {
        Hit::Close => unsafe {
            let _ = DestroyWindow(hwnd);
            // Closing the first page means: no, thank you.
            if asked.is_some() {
                crate::welcomed(Welcome { can_install: false, on: [false; 5] });
            }
        },
        Hit::Choice(i) => {
            with_app(|a| {
                a.settings_view(|v| {
                    if let Some(w) = &mut v.welcome {
                        w.on[i] = !w.on[i];
                    }
                })
            });
        }
        Hit::Start => {
            let Some(w) = asked else { return };
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            crate::welcomed(w);
        }
        Hit::Section(_) if asked.is_some() => {}
        Hit::Section(i) => {
            with_app(|a| a.settings_view(|v| (v.section, v.capturing, v.problem, v.browser) = (i, None, "", None)));
        }
        Hit::Back => {
            with_app(|a| a.settings_view(|v| (v.browser, v.problem, v.hover, v.focus) = (None, "", None, None)));
        }
        Hit::Project(i) => {
            let project = with_app(|a| a.settings.as_ref()?.view.browser.as_ref()?.projects.as_ref()?.get(i).cloned()).flatten();
            let Some(project) = project else { return };
            if !project.video && !engine::ready() {
                with_app(|a| a.settings_view(|v| v.problem = "Open it once first, then choose again"));
                return;
            }
            with_app(|a| {
                let path = project.path.to_string_lossy().into_owned();
                if project.video {
                    a.config.video = path;
                    a.set_wallpaper(4);
                    a.config.save();
                } else {
                    a.show_engine(path);
                }
                a.settings_view(|v| v.problem = "");
            });
        }
        Hit::Command(id::ENGINE) => browse(),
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
        engine::WM_ENGINE => {
            with_app(|a| {
                if let Some(b) = a.settings.as_mut().and_then(|s| s.view.browser.as_mut()) {
                    b.collect(&a.f);
                    a.scroll_projects(0);
                }
            });
        }
        WM_MOUSEWHEEL => {
            let up = (wparam.0 >> 16) as i16 > 0;
            with_app(|a| a.scroll_projects(if up { -1 } else { 1 }));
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
            let Some(view) = with_app(|a| a.settings.as_ref().map(|s| (s.view.capturing, s.view.focus, s.view.section, s.view.browser.is_some()))).flatten() else { return LRESULT(0) };
            if let Some(which) = view.0 {
                with_app(|a| a.capture(which, code, keys::held()));
                return LRESULT(0);
            }
            if msg == WM_SYSKEYDOWN {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            match VIRTUAL_KEY(code as u16) {
                VK_ESCAPE | VK_BACK if view.3 => act(hwnd, Hit::Back),
                VK_ESCAPE => act(hwnd, Hit::Close),
                VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT if view.3 => {
                    let step = match VIRTUAL_KEY(code as u16) {
                        VK_UP => -1,
                        VK_DOWN => 1,
                        VK_PRIOR => -(DOWN as isize),
                        _ => DOWN as isize,
                    };
                    with_app(|a| a.scroll_projects(step));
                }
                VK_RETURN | VK_SPACE => {
                    // Holding the key down must not flip a switch over and over.
                    let welcome = with_app(|a| a.settings.as_ref().is_some_and(|s| s.view.welcome.is_some())) == Some(true);
                    let usual = (welcome && code == VK_RETURN.0 as u32).then_some(Hit::Start);
                    if let Some(hit) = view.1.or(usual).filter(|_| lparam.0 & (1 << 30) == 0) {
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
                        hits.rotate_left(if s.view.welcome.is_some() { 1 } else { 1 + SECTIONS.len() });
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
        let facts = Facts { config: &config, startup: false, keys_ok: [true, false], accent: 0xffffff, library: &Library::sample(), newer: None, looked: "", installed: true, calendar: "" };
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
        for can_install in [true, false] {
            let all = items(&View { welcome: Some(Welcome { can_install, ..Default::default() }), ..Default::default() }, &facts);
            assert_eq!(all.len(), if can_install { 7 } else { 6 });
            for (i, a) in all.iter().enumerate() {
                let r = a.area;
                assert!(r.x + r.w <= W - 12.0 && r.y + r.h <= H - 12.0, "{:?}", a.hit);
                assert!(all[i + 1..].iter().all(|b| r.x + r.w <= b.area.x || b.area.x + b.area.w <= r.x || r.y + r.h <= b.area.y || b.area.y + b.area.h <= r.y), "{:?}", a.hit);
            }
        }
        for (count, scroll) in [(0, 0), (5, 0), (41, 0), (41, 8)] {
            let mut browser = Browser::sample(count);
            browser.scroll = scroll;
            let browser = Some(browser);
            let all = items(&View { section: WALLPAPER, browser, ..Default::default() }, &facts);
            let shown = all.iter().filter(|i| matches!(i.hit, Hit::Project(_))).count();
            assert_eq!(shown, (count - scroll * ACROSS).min(ACROSS * DOWN));
            for (i, a) in all.iter().enumerate() {
                let r = a.area;
                assert!(r.x + r.w <= W - 12.0 && r.y + r.h <= H - 12.0, "{:?}", a.hit);
                assert!(all[i + 1..].iter().all(|b| r.x + r.w <= b.area.x || b.area.x + b.area.w <= r.x || r.y + r.h <= b.area.y || b.area.y + b.area.h <= r.y), "{:?}", a.hit);
            }
        }
        // Everything the old tray menu could do is still reachable.
        for id in [100, 101, 102, 103, 104, 105, 110, 111, 401, 402, 403, 404, 405, 406, 407, 410, 411, 412, 413, 414, 415, 200, 201, 202, 203, 210, 211, 300, 302, 303, 304, 305, 306, 307, 308, 320, 321, 322, 323, 324, 325, 501, 502, 503, 504, 510, 511, 520, 521] {
            assert!(seen.contains(&id), "{id} is missing");
        }
        assert!((0..THEMES.len()).all(|i| seen.contains(&(id::THEME + i))));
    }
}
