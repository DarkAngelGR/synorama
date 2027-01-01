//! The island at the top of the screen. Coordinates are device independent pixels.
use crate::audio;
use crate::calendar;
use crate::clock::{Clock, Event, Kind};
use crate::draw::*;
use crate::library::View;
use crate::mixer::Notice;
use crate::pages::{self, Extras, Look, Page, TABS};
use crate::system::{self, Media, Stats};
use crate::themes;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::SYSTEMTIME;

pub const WIDTH: f32 = 440.0;
pub const HEIGHT: f32 = 244.0;

const GREY: u32 = 0x8e8e93;
const ORANGE: u32 = 0xff9f0a;
pub const OPEN_W: f32 = 400.0;
pub const LEFT: f32 = (WIDTH - OPEN_W) / 2.0;
const TOP: f32 = 3.0;
/// Width of one small picture at the bottom.
const TAB: f32 = 164.5 / TABS.len() as f32;

#[derive(Clone, Copy, PartialEq)]
pub enum Hit {
    Previous,
    Play,
    Next,
    Seek,
    Mute,
    Volume,
    Tab(Page),
    Clip(usize),
    ClipRemove(usize),
    ClipSwitch,
    ClipClear,
    Shelf(usize),
    ShelfRemove(usize),
    ShelfAll,
    ShelfClear,
    Speaker(usize),
    AppMute(usize),
    AppLevel(usize),
    View(Kind),
    Preset(usize),
    StartPause,
    Reset,
    Units,
    Town,
    /// Asks for a calendar link.
    Calendar,
    Lyric(usize),
    LibraryView(View),
    Search,
    Found(usize),
    Request,
    Connect,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Open,
    Volume,
    Notice,
    Alarm,
    Playing,
    Timer,
    Idle,
}

pub struct Island {
    pub open: bool,
    w: f32,
    h: f32,
    speed_w: f32,
    speed_h: f32,
    pub hover: Option<Hit>,
    /// The closed pill shows the volume until this moment.
    pub volume_until: Option<Instant>,
    pub page: Page,
    pub scroll: usize,
    /// The keyboard is in charge of the open island.
    pub keys: bool,
    /// The clipboard row Enter will paste.
    pub picked: usize,
    /// Files are being held over the island.
    pub dropping: bool,
    notice: Option<(Notice, Instant)>,
    pub clock: Clock,
    /// The countdown has finished and not been looked at yet.
    pub alarm: bool,
    /// Picture and temperature for the closed island.
    pub outside: Option<(&'static str, String)>,
}

pub const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];

pub fn volume_bar(has_song: bool) -> Rect {
    Rect::new(LEFT + 52.0, if has_song { 166.0 } else { 78.0 }, OPEN_W - 120.0, 24.0)
}

pub fn seek_bar() -> Rect {
    Rect::new(LEFT + 66.0, 94.0, OPEN_W - 132.0, 18.0)
}

pub fn clock_time(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

impl Island {
    pub fn new() -> Island {
        Island {
            open: false,
            w: 104.0,
            h: 30.0,
            speed_w: 0.0,
            speed_h: 0.0,
            hover: None,
            volume_until: None,
            page: Page::Home,
            scroll: 0,
            keys: false,
            picked: 0,
            dropping: false,
            notice: None,
            clock: Clock::new(),
            alarm: false,
            outside: None,
        }
    }

    pub fn show_page(&mut self, page: Page) {
        (self.page, self.scroll, self.hover, self.picked) = (page, 0, None, 0);
    }

    /// Shows a short message while the island is closed.
    pub fn say(&mut self, notice: Notice) {
        self.notice = Some((notice, Instant::now() + Duration::from_millis(3500)));
    }

    /// For what should not be missed.
    pub fn say_longer(&mut self, notice: Notice) {
        self.notice = Some((notice, Instant::now() + Duration::from_secs(9)));
    }

    /// True once, at the moment a countdown ends.
    pub fn timer_finished(&mut self) -> bool {
        let say = |text: &str| Notice { icon: "\u{E916}", text: text.into() };
        match self.clock.poll(Instant::now()) {
            Some(Event::TimerDone) => self.alarm = true,
            Some(Event::BreakStarts) => self.say(say("Time for a break")),
            Some(Event::FocusStarts) => self.say(say("Back to focus")),
            None => return false,
        }
        true
    }

    fn message(&self) -> Option<&Notice> {
        self.notice.as_ref().filter(|(_, until)| Instant::now() < *until).map(|(n, _)| n)
    }

    fn mode(&self, media: &Media) -> Mode {
        if self.open {
            Mode::Open
        } else if self.volume_until.is_some_and(|t| Instant::now() < t) {
            Mode::Volume
        } else if self.message().is_some() {
            Mode::Notice
        } else if self.alarm {
            Mode::Alarm
        } else if media.playing {
            Mode::Playing
        } else if self.clock.pill(Instant::now()).is_some() {
            Mode::Timer
        } else {
            Mode::Idle
        }
    }

    fn target(&self, media: &Media) -> (f32, f32) {
        match self.mode(media) {
            Mode::Open => (OPEN_W, if media.has_song() || self.page != Page::Home { 226.0 } else { 138.0 }),
            Mode::Notice => {
                let letters = self.message().map_or(0, |n| n.text.chars().count());
                ((64.0 + letters as f32 * 7.4).clamp(160.0, 400.0), 34.0)
            }
            Mode::Volume => (240.0, 34.0),
            Mode::Alarm => (200.0, 34.0),
            Mode::Playing => (if self.clock.pill(Instant::now()).is_some() { 304.0 } else { 268.0 }, 34.0),
            Mode::Timer => (156.0, 30.0),
            Mode::Idle => (if self.outside.is_some() { 148.0 } else { 104.0 }, 30.0),
        }
    }

    pub fn settled(&self, media: &Media) -> bool {
        (self.w, self.h) == self.target(media)
    }

    /// Moves one spring step. Returns true while still moving.
    pub fn step(&mut self, media: &Media) -> bool {
        let (tw, th) = self.target(media);
        self.speed_w = (self.speed_w + (tw - self.w) * 0.16) * 0.62;
        self.speed_h = (self.speed_h + (th - self.h) * 0.16) * 0.62;
        self.w += self.speed_w;
        self.h += self.speed_h;
        if (tw - self.w).abs() + (th - self.h).abs() < 0.6 && self.speed_w.abs() + self.speed_h.abs() < 0.4 {
            (self.w, self.h) = (tw, th);
            (self.speed_w, self.speed_h) = (0.0, 0.0);
            return false;
        }
        true
    }

    pub fn settle(&mut self, media: &Media) {
        (self.w, self.h) = self.target(media);
    }

    pub fn body(&self) -> Rect {
        Rect::new((WIDTH - self.w) / 2.0, TOP, self.w, self.h)
    }

    fn buttons(&self, media: &Media, extras: &Extras) -> Vec<(Hit, Rect)> {
        if !self.open {
            return Vec::new();
        }
        let footer = TOP + self.target(media).1 - 33.0;
        let mut v: Vec<(Hit, Rect)> =
            (0..TABS.len()).map(|i| (Hit::Tab(TABS[i].0), Rect::new(LEFT + 105.0 + i as f32 * TAB, footer, TAB, 26.0))).collect();
        if self.page != Page::Home {
            v.extend(pages::buttons(self.page, self.scroll, extras, &self.clock));
            return v;
        }
        if media.has_song() {
            let middle = WIDTH / 2.0;
            v.push((Hit::Previous, Rect::new(middle - 74.0, 122.0, 36.0, 36.0)));
            v.push((Hit::Play, Rect::new(middle - 20.0, 120.0, 40.0, 40.0)));
            v.push((Hit::Next, Rect::new(middle + 38.0, 122.0, 36.0, 36.0)));
            if extras.online.lyrics_on {
                v.push((Hit::Tab(Page::Lyrics), Rect::new(LEFT + OPEN_W - 54.0, 122.0, 36.0, 36.0)));
            }
            if media.length > 0.0 {
                v.push((Hit::Seek, seek_bar()));
            }
        }
        let bar = volume_bar(media.has_song());
        v.push((Hit::Mute, Rect::new(LEFT + 14.0, bar.y - 4.0, 32.0, 32.0)));
        v.push((Hit::Volume, bar));
        v
    }

    pub fn hit(&self, media: &Media, extras: &Extras, x: f32, y: f32) -> Option<Hit> {
        self.buttons(media, extras).into_iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| h)
    }

    pub fn draw(&self, p: &Painter, media: &Media, extras: &Extras, stats: &Stats, now: &SYSTEMTIME, seconds: f32) {
        let body = self.body();
        let radius = if self.h < 44.0 { self.h / 2.0 } else { 32.0 };
        // An invisible strip up to the screen edge, so flicking the mouse to the top finds the pill.
        p.round(Rect::new(body.x, 0.0, body.w, TOP + 2.0), 0.0, rgba(0x000000, 0.005));
        p.round(body, radius, rgba(themes::now().pill, 1.0));
        p.clip(body);
        let time = format!("{:02}:{:02}", now.wHour, now.wMinute);
        let white = rgba(0xffffff, 1.0);
        let grey = rgba(GREY, 1.0);
        let accent = rgba(media.accent(), 1.0);
        let mode = self.mode(media);
        let lit = media.has_song() && matches!(mode, Mode::Open | Mode::Playing);
        if lit {
            if let Some(blur) = &media.blur {
                // Gently breathes while the music plays. Not when closed, where only the bars are redrawn.
                let pulse = if media.playing && mode == Mode::Open { 0.05 * (seconds * 1.6).sin() } else { 0.0 };
                p.wash(blur, body, radius, 0.72 + pulse);
                let (shade, top, bottom) = if light() { (themes::now().card[0], 0.74, 0.86) } else { (themes::now().pill, 0.22, 0.68) };
                // Only a hint of the cover is left when the theme decides the colours.
                let (top, bottom) = if media.themed { (0.84, 0.90) } else { (top, bottom) };
                p.gradient(body, radius, rgba(shade, top), rgba(shade, bottom));
            }
        }
        if mode == Mode::Open {
            p.gradient(Rect::new(body.x, body.y, body.w, 46.0), radius, rgba(0xffffff, 0.07), rgba(0xffffff, 0.0));
        }
        let edge = Rect::new(body.x + 0.75, body.y + 0.75, body.w - 1.5, body.h - 1.5);
        let edge_color = match mode {
            Mode::Alarm => rgba(ORANGE, 0.9),
            _ if lit => rgba(media.accent(), 0.65),
            _ => rgba(0xffffff, 0.12),
        };
        p.outline(edge, radius, edge_color);
        let soft = if lit { rgba(0xffffff, 0.72) } else { grey };
        // Contents fade in while the island is still changing size.
        let target = self.target(media);
        let fade = (1.0 - (self.w - target.0).abs() / 110.0).clamp(0.0, 1.0);
        p.opacity.set(fade);
        let middle = body.y + body.h / 2.0;

        match mode {
            Mode::Open => self.draw_open(p, media, extras, stats, now, seconds, &time, soft),
            Mode::Volume => {
                let (level, muted) = system::volume();
                let icon = if muted { "\u{E74F}" } else { "\u{E767}" };
                p.text(icon, Rect::new(body.x + 10.0, body.y, 24.0, body.h), 14.0, false, white, Align::Center, ICONS, false);
                p.bar(Rect::new(body.x + 42.0, middle - 3.0, body.w - 98.0, 6.0), level, white);
                p.text(&format!("{}%", (level * 100.0).round()), Rect::new(body.x + body.w - 52.0, body.y, 40.0, body.h), 12.0, true, white, Align::Right, TEXT, false);
            }
            Mode::Notice => {
                if let Some(n) = self.message() {
                    p.text(n.icon, Rect::new(body.x + 10.0, body.y, 24.0, body.h), 14.0, false, white, Align::Center, ICONS, false);
                    p.text(&n.text, Rect::new(body.x + 40.0, body.y, body.w - 54.0, body.h), 12.5, true, white, Align::Left, TEXT, false);
                }
            }
            Mode::Alarm => p.text("Time's up", body, 13.5, true, rgba(ORANGE, 1.0), Align::Center, TEXT, false),
            Mode::Playing => {
                p.art(media.art.as_ref(), Rect::new(body.x + 8.0, middle - 12.0, 24.0, 24.0), 12.0);
                let mut end = body.x + body.w - 34.0;
                if self.bars(media).is_none() {
                    p.equalizer(end, middle, 20.0, audio::levels(), accent);
                }
                if let Some((left, going)) = self.clock.pill(Instant::now()) {
                    end -= 46.0;
                    p.text(&clock_time(left), Rect::new(end, body.y, 40.0, body.h), 11.5, true, if going { rgba(ORANGE, 1.0) } else { grey }, Align::Right, TEXT, false);
                }
                let title = Rect::new(body.x + 42.0, body.y, end - body.x - 50.0, body.h);
                p.text(&media.title, title, 12.0, true, white, Align::Left, TEXT, false);
            }
            Mode::Timer => {
                p.text(&time, Rect::new(body.x + 16.0, body.y, 60.0, body.h), 13.5, true, white, Align::Left, TEXT, false);
                let (left, going) = self.clock.pill(Instant::now()).unwrap_or((0.0, false));
                let left = clock_time(left);
                p.text(&left, Rect::new(body.x + body.w - 76.0, body.y, 60.0, body.h), 13.5, true, if going { rgba(ORANGE, 1.0) } else { grey }, Align::Right, TEXT, false);
            }
            Mode::Idle => match &self.outside {
                Some((picture, degrees)) => {
                    p.text(&time, Rect::new(body.x + 16.0, body.y, 50.0, body.h), 13.5, true, white, Align::Left, TEXT, false);
                    p.emoji(picture, Rect::new(body.x + 72.0, body.y, 26.0, body.h), 13.0);
                    p.text(degrees, Rect::new(body.x + 96.0, body.y, 38.0, body.h), 13.0, true, soft, Align::Right, TEXT, false);
                }
                None => p.text(&time, body, 13.5, true, white, Align::Center, TEXT, false),
            },
        }
        p.opacity.set(1.0);
        p.unclip();
    }

    /// What the main key does on this page.
    fn hint(&self, media: &Media, extras: &Extras) -> &'static str {
        match self.page {
            Page::Clipboard if !extras.clips.items.is_empty() => "Enter to paste",
            Page::Timer if self.clock.running() => "Space to pause",
            Page::Timer => "Space to start",
            Page::Home | Page::Lyrics if media.playing => "Space to pause",
            Page::Home | Page::Lyrics if media.has_song() => "Space to play",
            Page::Library if extras.library.view != View::Requests => "Tab for more",
            Page::Library if extras.library.settled() && !extras.library.found.is_empty() => "Enter to request",
            Page::Library => "Enter to search",
            _ => "Arrows to move",
        }
    }

    /// Where the moving bars are, if they are all that moves. `draw` then leaves them to Surface::bars.
    pub fn bars(&self, media: &Media) -> Option<Rect> {
        let body = self.body();
        (self.mode(media) == Mode::Playing && self.settled(media)).then(|| Rect::new(body.x + body.w - 36.0, body.y + body.h / 2.0 - 12.0, 24.0, 24.0))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_open(&self, p: &Painter, media: &Media, extras: &Extras, stats: &Stats, now: &SYSTEMTIME, seconds: f32, time: &str, soft: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F) {
        let body = self.body();
        let white = rgba(0xffffff, 1.0);
        let accent = rgba(media.accent(), 1.0);
        let weekday = DAYS[now.wDayOfWeek as usize % 7];
        let month = MONTHS[(now.wMonth as usize + 11) % 12];
        if self.page != Page::Home {
            let look = Look { accent: media.accent(), hover: self.hover, scroll: self.scroll, dropping: self.dropping, title: &media.title, artist: &media.artist, picked: self.keys.then_some(self.picked) };
            pages::draw(p, self.page, extras, &self.clock, &look);
        } else if media.has_song() {
            p.art(media.art.as_ref(), Rect::new(LEFT + 20.0, 20.0, 66.0, 66.0), 14.0);
            p.marquee(&media.title, Rect::new(LEFT + 100.0, 28.0, 238.0, 24.0), 15.0, true, white, seconds);
            p.marquee(&media.artist, Rect::new(LEFT + 100.0, 52.0, 238.0, 20.0), 12.5, false, soft, seconds);
            p.equalizer(LEFT + 354.0, 40.0, 24.0, audio::levels(), accent);
            if media.length > 0.0 {
                let at = media.position();
                let bar = seek_bar();
                let hovered = self.hover == Some(Hit::Seek);
                let thickness = if hovered { 7.0 } else { 4.0 };
                let fraction = (at / media.length) as f32;
                p.text(&clock_time(at), Rect::new(LEFT + 20.0, bar.y, 44.0, bar.h), 10.5, false, soft, Align::Left, TEXT, false);
                p.bar(Rect::new(bar.x, bar.y + (bar.h - thickness) / 2.0, bar.w, thickness), fraction, accent);
                if hovered {
                    p.circle(bar.x + bar.w * fraction.clamp(0.0, 1.0), bar.y + bar.h / 2.0, 7.0, white);
                }
                p.text(&clock_time(media.length), Rect::new(LEFT + OPEN_W - 64.0, bar.y, 44.0, bar.h), 10.5, false, soft, Align::Right, TEXT, false);
            }
        } else {
            p.text(time, Rect::new(LEFT + 22.0, 14.0, 150.0, 48.0), 34.0, true, white, Align::Left, TEXT, false);
            let moment = calendar::wall(now);
            let next = extras.online.agenda.next(moment);
            let y = if next.is_some() { 11.0 } else { 20.0 };
            p.text(&format!("{weekday}, {} {month}", now.wDay), Rect::new(LEFT + 150.0, y, 228.0, 36.0), 13.0, false, soft, Align::Right, TEXT, false);
            if let Some(e) = next {
                let when = e.when(moment);
                p.text(&format!("{when}  ·  {}", e.title), Rect::new(LEFT + 130.0, 38.0, 248.0, 22.0), 12.5, true, white, Align::Right, TEXT, false);
            }
        }

        let (level, muted) = system::volume();
        for (hit, r) in self.buttons(media, extras) {
            let hovered = self.hover == Some(hit);
            match hit {
                Hit::Seek => {}
                Hit::Tab(Page::Lyrics) => {
                    if hovered {
                        p.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0, rgba(0xffffff, 0.16));
                    }
                    p.text("\u{E8BD}", r, 15.0, false, white, Align::Center, ICONS, false);
                }
                Hit::Tab(page) => {
                    let (on, icon) = (self.page == page || (page == Page::Home && self.page == Page::Lyrics), TABS.iter().find(|t| t.0 == page).map_or("", |t| t.1));
                    if on || hovered {
                        p.round(Rect::new(r.x, r.y + 1.0, r.w, 24.0), 8.0, rgba(0xffffff, if on { 0.2 } else { 0.1 }));
                    }
                    // A dot on the timer tab while something is running.
                    if page == Page::Timer && self.clock.pill(Instant::now()).is_some() {
                        p.circle(r.x + r.w - 4.0, r.y + 6.0, 2.5, rgba(ORANGE, 1.0));
                    }
                    p.text(icon, r, 13.0, false, if on { white } else { soft }, Align::Center, ICONS, false);
                }
                Hit::Volume => {
                    let thickness = if hovered { 8.0 } else { 6.0 };
                    let bar = Rect::new(r.x, r.y + (r.h - thickness) / 2.0, r.w, thickness);
                    p.bar(bar, level, if muted { rgba(0xffffff, 0.35) } else { accent });
                    let label = if muted { "Muted".to_string() } else { format!("{}%", (level * 100.0).round()) };
                    p.text(&label, Rect::new(r.x + r.w + 6.0, r.y, 44.0, r.h), 12.0, false, soft, Align::Right, TEXT, false);
                }
                Hit::Play => {
                    let grow = if hovered { 1.5 } else { 0.0 };
                    p.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0 + grow, accent);
                    let icon = if media.playing { "\u{F8AE}" } else { "\u{F5B0}" };
                    p.text(icon, r, 16.0, false, on(accent), Align::Center, ICONS, false);
                }
                Hit::Previous | Hit::Next | Hit::Mute => {
                    if hovered {
                        p.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0, rgba(0xffffff, 0.16));
                    }
                    let icon = match hit {
                        Hit::Previous => "\u{F8AC}",
                        Hit::Next => "\u{F8AD}",
                        _ if muted => "\u{E74F}",
                        _ => "\u{E767}",
                    };
                    p.text(icon, r, 15.0, false, white, Align::Center, ICONS, false);
                }
                // Drawn by the page itself.
                _ => {}
            }
        }

        let footer = body.y + body.h - 31.0;
        let on_clock_page = !media.has_song() && self.page == Page::Home;
        let left = if self.keys {
            "Esc to close".to_string()
        } else if on_clock_page { "Synorama".to_string() } else { format!("{} {} {}  ·  {time}", &weekday[..3], now.wDay, &month[..3]) };
        p.text(&left, Rect::new(LEFT + 22.0, footer, 102.0, 22.0), 11.0, false, soft, Align::Left, TEXT, false);
        let right = if self.keys { self.hint(media, extras).to_string() } else { format!("CPU {}%  ·  RAM {}%", stats.cpu, stats.memory) };
        p.text(&right, Rect::new(LEFT + 272.0, footer, 110.0, 22.0), 11.0, false, soft, Align::Right, TEXT, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;
    use windows::Win32::Graphics::Imaging::GUID_WICPixelFormat32bppPBGRA;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

    fn playing(f: &Factories) -> (Island, Media) {
        let mut media = Media::new(|| {});
        (media.title, media.playing) = ("A song".into(), true);
        let colors: Vec<u8> = (0..25u32).flat_map(|i| [(i * 9) as u8, (200 - i * 5) as u8, (i * 4) as u8, 255]).collect();
        media.blur = unsafe { f.wic.CreateBitmapFromMemory(5, 5, &GUID_WICPixelFormat32bppPBGRA, 20, &colors) }.ok().and_then(|b| b.cast().ok());
        let mut island = Island::new();
        island.settle(&media);
        (island, media)
    }

    /// The bars drawn by hand must look like the ones Direct2D draws while the island changes size.
    #[test]
    fn bars_look_the_same_either_way() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let f = Factories::new().unwrap();
        let (island, media) = playing(&f);
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let px = |v: f32| (v * scale).round() as i32;
            let surface = Surface::new(&f, px(WIDTH), px(HEIGHT), scale).unwrap();
            let body = |p: &Painter| island.draw(p, &media, &Extras::default(), &Stats::default(), &SYSTEMTIME::default(), 1.0);
            surface.paint(&f, body);
            let empty = surface.pixels();
            let behind = surface.behind(island.bars(&media).unwrap());
            for levels in [[0.0; 4], [1.0, 0.3, 0.77, 0.5]] {
                surface.bars(&behind, levels, media.accent());
                let by_hand = surface.pixels();
                assert!(by_hand != empty);
                surface.paint(&f, |p| {
                    body(p);
                    let b = island.body();
                    p.equalizer(b.x + b.w - 34.0, b.y + b.h / 2.0, 20.0, levels, rgba(media.accent(), 1.0));
                });
                let direct = surface.pixels();
                let off: Vec<i32> = by_hand.iter().zip(&direct).map(|(a, b)| (0..4).map(|c| ((a >> (8 * c) & 255) as i32 - (b >> (8 * c) & 255) as i32).abs()).max().unwrap()).collect();
                // Only the soft edges may differ, and only a little.
                let worst = off.iter().max().unwrap();
                let total: i32 = off.iter().sum();
                println!("scale {scale}: worst {worst}, total {total}");
                assert!(*worst < 80 && total < (900.0 * scale * scale) as i32 * 4, "scale {scale}: worst {worst}, total {total}");
            }
        }
    }

    /// cargo test --release -- --ignored --nocapture bars_cost
    #[test]
    #[ignore]
    fn bars_cost() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let f = Factories::new().unwrap();
        let (island, media) = playing(&f);
        let full = Surface::new(&f, WIDTH as i32, HEIGHT as i32, 1.0).unwrap();
        full.paint(&f, |p| island.draw(p, &media, &Extras::default(), &Stats::default(), &SYSTEMTIME::default(), 1.0));
        let behind = full.behind(island.bars(&media).unwrap());
        let time = |draw: &dyn Fn()| {
            let began = Instant::now();
            (0..600).for_each(|_| draw());
            began.elapsed().as_secs_f64() * 1000.0 / 600.0
        };
        let a = time(&|| full.paint(&f, |p| island.draw(p, &media, &Extras::default(), &Stats::default(), &SYSTEMTIME::default(), 1.0)));
        let b = time(&|| full.bars(&behind, [0.5; 4], media.accent()));
        println!("whole island {a:.3} ms, only the bars {b:.3} ms");
    }
}
