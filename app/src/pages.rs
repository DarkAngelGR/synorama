//! The open island's extra pages: clipboard, file shelf, sound and timer.
use crate::calendar::Agenda;
use crate::clip::{self, Clips};
use crate::clock::{Clock, Kind, PRESETS};
use crate::draw::*;
use crate::island::{clock_time, Hit, DAYS, LEFT, OPEN_W};
use crate::library::Library;
use crate::library_page;
use crate::mixer::Mixer;
use crate::online::{describe, line_at, Lyrics, Online};
use crate::shelf::Shelf;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Home,
    Clipboard,
    Shelf,
    Sound,
    Timer,
    Weather,
    /// Coming events.
    Agenda,
    /// Radarr and Sonarr.
    Library,
    /// Reached from the home page rather than a tab.
    Lyrics,
}

pub const TABS: [(Page, &str); 8] = [
    (Page::Home, "\u{E80F}"),
    (Page::Clipboard, "\u{E77F}"),
    (Page::Shelf, "\u{E8B7}"),
    (Page::Sound, "\u{E9E9}"),
    (Page::Timer, "\u{E916}"),
    (Page::Weather, "\u{E706}"),
    (Page::Agenda, "\u{E787}"),
    (Page::Library, "\u{E8B2}"),
];

/// Everything the pages show.
#[derive(Default)]
pub struct Extras {
    pub clips: Clips,
    pub clips_on: bool,
    /// Something was just copied from the list.
    pub copied: Option<Instant>,
    pub shelf: Shelf,
    pub mixer: Mixer,
    pub online: Online,
    pub library: Library,
}

const ROWS: usize = 5;
const ROW: f32 = 30.0;
const LIST: f32 = 43.0;
const ACROSS: usize = 5;
const TILE_W: f32 = 72.0;
const TILE_H: f32 = 74.0;

const LYRIC_ROWS: usize = 6;
const LYRIC: f32 = 30.0;
/// Where lyrics are drawn, and the middle of the line being sung.
const WORDS: Rect = Rect::new(LEFT + 18.0, 38.0, OPEN_W - 36.0, 156.0);
const SINGING: f32 = 110.0;

/// Which line sits in the middle. It glides to each new line over a quarter of a second.
fn lyric_place(lines: &[(f64, String)], at: f64) -> f32 {
    match line_at(lines, at) {
        None => 0.0,
        Some(0) => 0.0,
        Some(i) => {
            let t = ((at - lines[i].0) / 0.25).clamp(0.0, 1.0) as f32;
            i as f32 - (1.0 - t) * (1.0 - t)
        }
    }
}

pub fn row(i: usize) -> Rect {
    Rect::new(LEFT + 14.0, LIST + i as f32 * ROW, OPEN_W - 28.0, ROW - 2.0)
}

fn tile(i: usize) -> Rect {
    Rect::new(LEFT + 20.0 + (i % ACROSS) as f32 * TILE_W, LIST + (i / ACROSS) as f32 * TILE_H, TILE_W - 4.0, TILE_H - 4.0)
}

/// The small cross in the corner of a row or tile.
fn cross(r: Rect, tile: bool) -> Rect {
    if tile {
        Rect::new(r.x + r.w - 20.0, r.y, 20.0, 20.0)
    } else {
        Rect::new(r.x + r.w - 28.0, r.y, 28.0, r.h)
    }
}

/// The level slider in an app's row.
pub fn app_bar() -> Rect {
    Rect::new(LEFT + 180.0, 0.0, 142.0, 0.0)
}

fn chip(from_right: f32, w: f32) -> Rect {
    Rect::new(LEFT + OPEN_W - 20.0 - from_right - w, 15.0, w, 22.0)
}

/// The scroll position, moved just enough to show row `i`.
pub fn reveal(scroll: usize, i: usize) -> usize {
    scroll.clamp((i + 1).saturating_sub(ROWS), i)
}

/// How far the list can scroll: whole rows.
pub fn furthest(page: Page, x: &Extras) -> usize {
    match page {
        Page::Clipboard => x.clips.items.len().saturating_sub(ROWS),
        Page::Shelf => x.shelf.items.len().div_ceil(ACROSS).saturating_sub(2),
        Page::Library => library_page::furthest(&x.library),
        Page::Agenda => x.online.agenda.coming(x.online.agenda.now).len().saturating_sub(ROWS),
        Page::Sound => (x.mixer.devices.len() + x.mixer.apps.len()).saturating_sub(ROWS),
        Page::Lyrics => match &x.online.lyrics {
            Lyrics::Plain(lines) => lines.len().saturating_sub(LYRIC_ROWS),
            _ => 0,
        },
        _ => 0,
    }
}

fn views() -> [(Kind, &'static str, Rect); 3] {
    let at = |i: f32| Rect::new(LEFT + 50.0 + i * 100.0, 14.0, 96.0, 24.0);
    [(Kind::Timer, "Timer", at(0.0)), (Kind::Stopwatch, "Stopwatch", at(1.0)), (Kind::Focus, "Focus", at(2.0))]
}

/// Everything that can be clicked. Earlier entries win where they overlap.
pub fn buttons(page: Page, scroll: usize, x: &Extras, clock: &Clock) -> Vec<(Hit, Rect)> {
    let mut v = Vec::new();
    match page {
        Page::Home => {}
        Page::Library => v = library_page::buttons(&x.library, scroll),
        Page::Agenda => {
            if !x.online.agenda.on {
                v.push((Hit::Calendar, Rect::new(LEFT + OPEN_W / 2.0 - 70.0, 146.0, 140.0, 28.0)));
            }
        }
        Page::Weather => {
            v.push((Hit::Units, chip(0.0, 40.0)));
            v.push((Hit::Town, if x.online.town.is_some() { chip(46.0, 60.0) } else { Rect::new(LEFT + OPEN_W / 2.0 - 60.0, 146.0, 120.0, 28.0) }));
        }
        Page::Lyrics => {
            if let Lyrics::Timed(lines) = &x.online.lyrics {
                let place = lyric_place(lines, x.online.at);
                for i in 0..lines.len() {
                    let y = SINGING + (i as f32 - place) * LYRIC;
                    if (y - SINGING).abs() < 70.0 {
                        v.push((Hit::Lyric(i), Rect::new(WORDS.x, y - LYRIC / 2.0, WORDS.w, LYRIC)));
                    }
                }
            }
        }
        Page::Clipboard => {
            v.push((Hit::ClipSwitch, chip(0.0, 40.0)));
            if !x.clips.items.is_empty() {
                v.push((Hit::ClipClear, chip(46.0, 50.0)));
            }
            for (slot, i) in (scroll..x.clips.items.len()).take(ROWS).enumerate() {
                v.push((Hit::ClipRemove(i), cross(row(slot), false)));
                v.push((Hit::Clip(i), row(slot)));
            }
        }
        Page::Shelf => {
            if !x.shelf.items.is_empty() {
                v.push((Hit::ShelfClear, chip(0.0, 50.0)));
                v.push((Hit::ShelfAll, chip(56.0, 74.0)));
            }
            for (slot, i) in (scroll * ACROSS..x.shelf.items.len()).take(2 * ACROSS).enumerate() {
                v.push((Hit::ShelfRemove(i), cross(tile(slot), true)));
                v.push((Hit::Shelf(i), tile(slot)));
            }
        }
        Page::Sound => {
            let devices = x.mixer.devices.len();
            for (slot, i) in (scroll..devices + x.mixer.apps.len()).take(ROWS).enumerate() {
                let r = row(slot);
                if i < devices {
                    v.push((Hit::Speaker(i), r));
                } else {
                    let bar = app_bar();
                    v.push((Hit::AppMute(i - devices), Rect::new(r.x, r.y, 32.0, r.h)));
                    v.push((Hit::AppLevel(i - devices), Rect::new(bar.x, r.y, bar.w, r.h)));
                }
            }
        }
        Page::Timer => {
            v.extend(views().map(|(kind, _, r)| (Hit::View(kind), r)));
            if clock.view == Kind::Timer && !clock.started() {
                v.extend((0..PRESETS.len()).map(|i| (Hit::Preset(i), Rect::new(LEFT + 64.0 + i as f32 * 70.0, 122.0, 62.0, 24.0))));
            }
            let middle = LEFT + OPEN_W / 2.0;
            if clock.started() {
                v.push((Hit::StartPause, Rect::new(middle - 98.0, 158.0, 94.0, 28.0)));
                v.push((Hit::Reset, Rect::new(middle + 4.0, 158.0, 94.0, 28.0)));
            } else {
                v.push((Hit::StartPause, Rect::new(middle - 55.0, 158.0, 110.0, 28.0)));
            }
        }
    }
    v
}

pub struct Look<'a> {
    pub accent: u32,
    pub hover: Option<Hit>,
    pub scroll: usize,
    /// Files are being held over the island.
    pub dropping: bool,
    pub title: &'a str,
    pub artist: &'a str,
    /// The selected row while the keyboard is in charge.
    pub picked: Option<usize>,
}

pub const SOFT: (u32, f32) = (0xffffff, 0.66);

fn heading(p: &Painter, text: &str) {
    p.text(text, Rect::new(LEFT + 22.0, 14.0, 180.0, 24.0), 14.0, true, rgba(0xffffff, 1.0), Align::Left, TEXT, false);
}

pub fn empty(p: &Painter, icon: &str, text: &str) {
    let soft = rgba(SOFT.0, SOFT.1);
    p.text(icon, Rect::new(LEFT, 74.0, OPEN_W, 36.0), 26.0, false, soft, Align::Center, ICONS, false);
    p.text(text, Rect::new(LEFT + 20.0, 114.0, OPEN_W - 40.0, 22.0), 12.5, false, soft, Align::Center, TEXT, false);
}

fn small_cross(p: &Painter, r: Rect, hot: bool) {
    p.text("\u{E711}", r, 9.0, false, rgba(0xffffff, if hot { 1.0 } else { 0.5 }), Align::Center, ICONS, false);
}

/// A thin marker showing there is more above or below.
pub fn scrollbar(p: &Painter, look: &Look, furthest: usize) {
    if furthest > 0 {
        let (track, shown) = (ROWS as f32 * ROW - 4.0, ROWS as f32);
        let h = (track * shown / (shown + furthest as f32)).max(18.0);
        let y = LIST + (track - h) * look.scroll as f32 / furthest as f32;
        p.round(Rect::new(LEFT + OPEN_W - 10.0, y, 3.0, h), 1.5, rgba(0xffffff, 0.3));
    }
}

pub fn draw(p: &Painter, page: Page, x: &Extras, clock: &Clock, look: &Look) {
    let (white, soft, accent) = (rgba(0xffffff, 1.0), rgba(SOFT.0, SOFT.1), rgba(look.accent, 1.0));
    let all = buttons(page, look.scroll, x, clock);
    let hot = |h: Hit| look.hover == Some(h);
    let pill = |r: Rect, text: &str, on: bool, hovered: bool| {
        let back = if on { accent } else { rgba(0xffffff, if hovered { 0.22 } else { 0.11 }) };
        p.round(r, r.h / 2.0, back);
        p.text(text, r, 11.5, true, if on { self::on(accent) } else { white }, Align::Center, TEXT, false);
    };
    match page {
        Page::Home => return,
        Page::Library => return library_page::draw(p, &x.library, look),
        Page::Weather => weather(p, &x.online),
        Page::Agenda => agenda(p, &x.online.agenda, look),
        Page::Lyrics => lyrics(p, &x.online, look),
        Page::Clipboard => {
            heading(p, if x.copied.is_some_and(|t| t.elapsed().as_millis() < 1500) { "Copied" } else { "Clipboard" });
            if !x.clips_on {
                empty(p, "\u{E77F}", "Clipboard history is off");
            } else if x.clips.items.is_empty() {
                empty(p, "\u{E77F}", "Text you copy shows up here");
            }
        }
        Page::Shelf => {
            heading(p, "Shelf");
            if x.shelf.items.is_empty() && !look.dropping {
                empty(p, "\u{E8B7}", "Drop files on the island, drag them out later");
            }
        }
        Page::Sound => {
            heading(p, "Sound");
            if x.mixer.devices.is_empty() && x.mixer.apps.is_empty() {
                empty(p, "\u{E767}", "Nothing is playing sound");
            }
        }
        Page::Timer => {
            let seconds = clock.digits(Instant::now());
            let mut digits = clock_time(seconds);
            if clock.view == Kind::Stopwatch {
                digits += &format!(".{}", (seconds * 10.0) as u64 % 10);
            }
            p.text(&digits, Rect::new(LEFT, 42.0, OPEN_W, 56.0), 42.0, true, white, Align::Center, TEXT, false);
            p.text(&clock.caption(), Rect::new(LEFT, 97.0, OPEN_W, 20.0), 11.5, false, soft, Align::Center, TEXT, false);
        }
    }
    for (hit, r) in all {
        match hit {
            Hit::ClipSwitch => pill(r, if x.clips_on { "On" } else { "Off" }, x.clips_on, hot(hit)),
            Hit::Units => pill(r, if x.online.fahrenheit { "°F" } else { "°C" }, false, hot(hit)),
            Hit::Town => pill(r, if x.online.town.is_some() { "Town" } else { "Choose a town" }, x.online.town.is_none(), hot(hit)),
            Hit::Calendar => pill(r, "Add a calendar...", true, hot(hit)),
            Hit::ClipClear | Hit::ShelfClear => pill(r, "Clear", false, hot(hit)),
            Hit::ShelfAll => pill(r, "Drag all", false, hot(hit)),
            Hit::ClipRemove(i) if hot(hit) || hot(Hit::Clip(i)) => small_cross(p, r, hot(hit)),
            Hit::ShelfRemove(i) if hot(hit) || hot(Hit::Shelf(i)) => small_cross(p, r, hot(hit)),
            Hit::Clip(i) => {
                let lit = look.picked.map_or(hot(hit) || hot(Hit::ClipRemove(i)), |at| at == i);
                p.round(r, 8.0, rgba(0xffffff, if lit { 0.18 } else { 0.06 }));
                let mut indent = 10.0;
                if look.picked.is_some() {
                    indent = 28.0;
                    let number = (i - look.scroll + 1).to_string();
                    p.text(&number, Rect::new(r.x, r.y, indent, r.h), 11.0, true, if lit { accent } else { soft }, Align::Center, TEXT, false);
                }
                p.text(&clip::preview(&x.clips.items[i]), Rect::new(r.x + indent, r.y, r.w - 32.0 - indent, r.h), 12.0, false, white, Align::Left, TEXT, false);
            }
            Hit::Shelf(i) => {
                let item = &x.shelf.items[i];
                if hot(hit) || hot(Hit::ShelfRemove(i)) {
                    p.round(r, 10.0, rgba(0xffffff, 0.14));
                }
                if let Some(icon) = &item.icon {
                    p.picture(icon, Rect::new(r.x + r.w / 2.0 - 16.0, r.y + 9.0, 32.0, 32.0));
                }
                p.text(&item.name, Rect::new(r.x + 3.0, r.y + 46.0, r.w - 6.0, 18.0), 10.5, false, white, Align::Center, TEXT, false);
            }
            Hit::Speaker(i) => {
                let d = &x.mixer.devices[i];
                p.round(r, 8.0, rgba(0xffffff, if hot(hit) { 0.16 } else if d.current { 0.11 } else { 0.05 }));
                p.text("\u{E7F5}", Rect::new(r.x, r.y, 32.0, r.h), 13.0, false, if d.current { accent } else { soft }, Align::Center, ICONS, false);
                p.text(&d.name, Rect::new(r.x + 34.0, r.y, r.w - 70.0, r.h), 12.0, d.current, white, Align::Left, TEXT, false);
                if d.current {
                    p.text("\u{E73E}", Rect::new(r.x + r.w - 32.0, r.y, 28.0, r.h), 12.0, false, accent, Align::Center, ICONS, false);
                }
            }
            Hit::AppMute(i) => {
                let a = &x.mixer.apps[i];
                let icon = if a.muted { "\u{E74F}" } else { "\u{E767}" };
                p.text(icon, r, 13.0, false, if hot(hit) { white } else { soft }, Align::Center, ICONS, false);
                p.text(&a.name, Rect::new(r.x + 34.0, r.y, 128.0, r.h), 12.0, false, white, Align::Left, TEXT, false);
            }
            Hit::AppLevel(i) => {
                let a = &x.mixer.apps[i];
                let thick = if hot(hit) { 8.0 } else { 6.0 };
                p.bar(Rect::new(r.x, r.y + (r.h - thick) / 2.0, r.w, thick), a.level, if a.muted { rgba(0xffffff, 0.35) } else { accent });
                p.text(&format!("{}%", (a.level * 100.0).round()), Rect::new(r.x + r.w + 4.0, r.y, 42.0, r.h), 11.0, false, soft, Align::Right, TEXT, false);
            }
            Hit::View(kind) => {
                let name = views().into_iter().find(|v| v.0 == kind).map_or("", |v| v.1);
                if clock.view == kind || hot(hit) {
                    p.round(r, r.h / 2.0, rgba(0xffffff, if clock.view == kind { 0.2 } else { 0.1 }));
                }
                p.text(name, r, 12.0, clock.view == kind, if clock.view == kind { white } else { soft }, Align::Center, TEXT, false);
            }
            Hit::Preset(i) => pill(r, &format!("{} min", PRESETS[i]), false, hot(hit)),
            Hit::StartPause => pill(r, if clock.running() { "Pause" } else if clock.started() { "Resume" } else { "Start" }, true, hot(hit)),
            Hit::Reset => pill(r, "Reset", false, hot(hit)),
            _ => {}
        }
    }
    if matches!(page, Page::Clipboard | Page::Shelf | Page::Sound) {
        scrollbar(p, look, furthest(page, x));
    }
    if page == Page::Shelf && look.dropping {
        let area = Rect::new(LEFT + 16.0, LIST - 2.0, OPEN_W - 32.0, 150.0);
        p.round(area, 16.0, rgba(pick(0x000000, ALWAYS_WHITE), 0.72));
        p.outline(area, 16.0, accent);
        p.text("Drop to keep here", area, 14.0, true, white, Align::Center, TEXT, false);
    }
}

fn agenda(p: &Painter, a: &Agenda, look: &Look) {
    let (white, soft, accent) = (rgba(0xffffff, 1.0), rgba(SOFT.0, SOFT.1), rgba(look.accent, 1.0));
    heading(p, "Coming up");
    if !a.on {
        p.text("\u{E787}", Rect::new(LEFT, 52.0, OPEN_W, 40.0), 28.0, false, soft, Align::Center, ICONS, false);
        p.text("See your events here and on the calendar widget", Rect::new(LEFT + 20.0, 98.0, OPEN_W - 40.0, 22.0), 12.5, false, white, Align::Center, TEXT, false);
        p.text("Works with Google, Outlook and iCloud", Rect::new(LEFT + 20.0, 118.0, OPEN_W - 40.0, 20.0), 11.5, false, soft, Align::Center, TEXT, false);
        return;
    }
    let now = a.now;
    let coming = a.coming(now);
    if coming.is_empty() {
        return empty(p, "\u{E787}", if !a.trouble.is_empty() { a.trouble } else if a.known { "Nothing planned for the coming weeks" } else { "Looking..." });
    }
    for (slot, e) in coming.iter().skip(look.scroll).take(ROWS).enumerate() {
        let (r, on) = (row(slot), e.now(now));
        p.round(r, 8.0, rgba(0xffffff, if on { 0.14 } else { 0.06 }));
        p.text(&e.day(now), Rect::new(r.x + 10.0, r.y, 84.0, r.h), 11.5, false, if on { accent } else { soft }, Align::Left, TEXT, false);
        p.text(&e.title, Rect::new(r.x + 96.0, r.y, r.w - 196.0, r.h), 12.0, true, white, Align::Left, TEXT, false);
        p.text(&e.hours(), Rect::new(r.x + r.w - 98.0, r.y, 88.0, r.h), 11.5, false, soft, Align::Right, TEXT, false);
    }
    scrollbar(p, look, coming.len().saturating_sub(ROWS));
}

fn weather(p: &Painter, o: &Online) {
    let (white, soft) = (rgba(0xffffff, 1.0), rgba(SOFT.0, SOFT.1));
    let Some(town) = &o.town else {
        heading(p, "Weather");
        let text = if o.trouble.is_empty() { "See the forecast for your town" } else { o.trouble };
        p.emoji("🌤️", Rect::new(LEFT, 62.0, OPEN_W, 44.0), 32.0);
        p.text(text, Rect::new(LEFT + 20.0, 112.0, OPEN_W - 40.0, 22.0), 12.5, false, soft, Align::Center, TEXT, false);
        return;
    };
    p.text(&town.name, Rect::new(LEFT + 22.0, 14.0, 228.0, 24.0), 14.0, true, white, Align::Left, TEXT, false);
    let Some(w) = o.current() else {
        return empty(p, "\u{E753}", if o.trouble.is_empty() { "Getting the forecast..." } else { o.trouble });
    };
    let (picture, words) = describe(w.code, w.daylight);
    p.emoji(picture, Rect::new(LEFT + 18.0, 42.0, 56.0, 52.0), 34.0);
    p.text(&o.degrees(w.now), Rect::new(LEFT + 80.0, 42.0, 96.0, 52.0), 36.0, true, white, Align::Left, TEXT, false);
    p.text(words, Rect::new(LEFT + 176.0, 46.0, 204.0, 22.0), 13.5, true, white, Align::Right, TEXT, false);
    let detail = format!("Feels {}  ·  Wind {}  ·  Rain {}%", o.degrees(w.feels), o.wind(w.wind), w.rain);
    p.text(&detail, Rect::new(LEFT + 146.0, 68.0, 234.0, 20.0), 11.5, false, soft, Align::Right, TEXT, false);
    for (i, d) in w.days.iter().take(6).enumerate() {
        let r = Rect::new(LEFT + 16.0 + i as f32 * 62.0, 102.0, 58.0, 88.0);
        p.round(r, 12.0, rgba(0xffffff, if i == 0 { 0.13 } else { 0.06 }));
        let name = if i == 0 { "Today" } else { &DAYS[d.weekday % 7][..3] };
        p.text(name, Rect::new(r.x, r.y + 5.0, r.w, 18.0), 11.0, true, if i == 0 { white } else { soft }, Align::Center, TEXT, false);
        p.emoji(describe(d.code, true).0, Rect::new(r.x, r.y + 23.0, r.w, 28.0), 19.0);
        p.text(&o.degrees(d.high), Rect::new(r.x, r.y + 50.0, r.w, 18.0), 12.5, true, white, Align::Center, TEXT, false);
        p.text(&o.degrees(d.low), Rect::new(r.x, r.y + 66.0, r.w, 16.0), 11.0, false, soft, Align::Center, TEXT, false);
    }
}

fn lyrics(p: &Painter, o: &Online, look: &Look) {
    let (white, soft) = (rgba(0xffffff, 1.0), rgba(SOFT.0, SOFT.1));
    let song = if look.artist.is_empty() { look.title.to_string() } else { format!("{}  ·  {}", look.title, look.artist) };
    p.text(&song, Rect::new(LEFT + 40.0, 13.0, OPEN_W - 80.0, 20.0), 11.5, true, soft, Align::Center, TEXT, false);
    let note = "\u{E8D6}";
    match &o.lyrics {
        Lyrics::Nothing if look.title.is_empty() => empty(p, note, "Play a song to see its lyrics"),
        Lyrics::Nothing | Lyrics::Looking => empty(p, note, "Looking for lyrics..."),
        Lyrics::Missing => empty(p, note, "No lyrics found for this one"),
        Lyrics::Instrumental => empty(p, note, "This one is instrumental"),
        Lyrics::Offline => empty(p, note, "Could not reach the lyrics service"),
        Lyrics::Plain(lines) => {
            for (slot, line) in lines.iter().skip(look.scroll).take(LYRIC_ROWS).enumerate() {
                p.text(line, Rect::new(WORDS.x, WORDS.y + slot as f32 * 26.0, WORDS.w, 26.0), 13.0, false, white, Align::Center, TEXT, false);
            }
            let furthest = lines.len().saturating_sub(LYRIC_ROWS);
            scrollbar(p, look, furthest);
        }
        Lyrics::Timed(lines) => {
            let (place, singing) = (lyric_place(lines, o.at), line_at(lines, o.at));
            p.clip(WORDS);
            for (i, (start, line)) in lines.iter().enumerate() {
                let away = (i as f32 - place).abs();
                if away > 3.2 {
                    continue;
                }
                let r = Rect::new(WORDS.x, SINGING + (i as f32 - place) * LYRIC - LYRIC / 2.0, WORDS.w, LYRIC);
                let strength = if look.hover == Some(Hit::Lyric(i)) { 0.95 } else { (0.62 - away * 0.17).max(0.1) };
                if singing != Some(i) {
                    p.text(line, r, 13.0, false, rgba(0xffffff, strength), Align::Center, TEXT, false);
                } else if p.measure(line, 17.0, true) <= r.w {
                    p.text(line, r, 17.0, true, white, Align::Center, TEXT, false);
                } else {
                    // Too long for the island: it slides along while it is sung.
                    p.marquee(line, r, 15.0, true, white, (o.at - start) as f32);
                }
            }
            p.unclip();
        }
    }
}
