//! Desktop widgets: calendar, now playing, system and notes.
//! Coordinates are relative to the card; the window is larger by MARGIN for the shadow.
use crate::calendar::{self, Agenda};
use crate::draw::*;
use crate::island::{clock_time, DAYS, MONTHS};
use crate::system::{Media, Stats};
use crate::themes;
use windows::Win32::Foundation::SYSTEMTIME;

pub const NAMES: [&str; 4] = ["Clock and calendar", "Now playing", "System", "Quick notes"];
pub const SIZES: [(f32, f32); 4] = [(260.0, 304.0), (260.0, 152.0), (260.0, 138.0), (260.0, 170.0)];
pub const MARGIN: f32 = 14.0;

const GREY: u32 = 0x8e8e93;
const LINE: f32 = 22.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Hit {
    Previous,
    Play,
    Next,
    Seek,
    Notes,
    /// A checkbox on this line of the notes.
    Check(usize),
}

const CONTROLS: [(Hit, f32); 3] = [(Hit::Previous, 60.0), (Hit::Play, 112.0), (Hit::Next, 164.0)];

fn control(left: f32) -> Rect {
    Rect::new(left, 106.0, 36.0, 36.0)
}

pub fn seek_bar() -> Rect {
    Rect::new(18.0, 84.0, SIZES[1].0 - 36.0, 16.0)
}

fn checkbox(line: &str) -> Option<(bool, &str)> {
    line.strip_prefix("- [ ]")
        .map(|t| (false, t.trim_start()))
        .or_else(|| line.strip_prefix("- [x]").map(|t| (true, t.trim_start())))
}

pub fn hit(kind: usize, x: f32, y: f32, notes: &str) -> Option<Hit> {
    match kind {
        1 if seek_bar().contains(x, y) => Some(Hit::Seek),
        1 => CONTROLS.into_iter().find(|(_, left)| control(*left).contains(x, y)).map(|(h, _)| h),
        // The title bar of the notes widget stays free for dragging.
        3 if y > 40.0 && y < SIZES[3].1 && x > 0.0 && x < SIZES[3].0 => {
            let row = ((y - 44.0) / LINE).max(0.0) as usize;
            let on_box = x < 42.0 && row < 5 && notes.lines().nth(row).is_some_and(|l| checkbox(l).is_some());
            Some(if on_box { Hit::Check(row) } else { Hit::Notes })
        }
        _ => None,
    }
}

fn days_in(month: u16, year: u16) -> u16 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

fn card(p: &Painter, w: f32, h: f32) {
    let r = Rect::new(0.0, 0.0, w, h);
    p.shadow(r, 24.0, MARGIN as i32 - 3);
    p.gradient(r, 24.0, rgba(themes::now().card[0], 0.90), rgba(themes::now().card[1], 0.93));
    p.outline(Rect::new(0.5, 0.5, w - 1.0, h - 1.0), 24.0, rgba(0xffffff, 0.11));
}

fn month(p: &Painter, now: &SYSTEMTIME, agenda: &Agenda) {
    let white = rgba(0xffffff, 1.0);
    let grey = rgba(GREY, 1.0);
    let red = rgba(0xff453a, 1.0);
    let weekday = DAYS[now.wDayOfWeek as usize % 7].to_uppercase();
    let month = MONTHS[(now.wMonth as usize + 11) % 12];
    p.text(&weekday, Rect::new(20.0, 14.0, 130.0, 18.0), 11.0, true, red, Align::Left, TEXT, false);
    p.text(&format!("{} {}", now.wDay, month), Rect::new(20.0, 32.0, 140.0, 24.0), 15.0, true, white, Align::Left, TEXT, false);
    let time = format!("{:02}:{:02}", now.wHour, now.wMinute);
    p.text(&time, Rect::new(110.0, 14.0, 130.0, 44.0), 32.0, true, white, Align::Right, TEXT, false);

    let cell = 32.0;
    let left = (260.0 - cell * 7.0) / 2.0;
    for (i, d) in ["M", "T", "W", "T", "F", "S", "S"].iter().enumerate() {
        p.text(d, Rect::new(left + i as f32 * cell, 70.0, cell, 20.0), 10.5, true, grey, Align::Center, TEXT, false);
    }
    // Column (Monday = 0) of the first day of this month.
    let today_column = (now.wDayOfWeek + 6) % 7;
    let first = (today_column + 35 - (now.wDay - 1)) % 7;
    let days = days_in(now.wMonth, now.wYear);
    let (previous_month, previous_year) = if now.wMonth == 1 { (12, now.wYear - 1) } else { (now.wMonth - 1, now.wYear) };
    let previous_days = days_in(previous_month, previous_year);
    let rows = (first + days).div_ceil(7);
    let moment = calendar::wall(now);
    let next = agenda.next(moment);
    // The next event takes a little of the room.
    let (room, size) = if next.is_some() { (160.0, 12.0) } else { (196.0, 14.0) };
    let first_day = moment.div_euclid(calendar::DAY) - (now.wDay as i64 - 1);
    for slot in 0..rows * 7 {
        let (col, row) = ((slot % 7) as f32, (slot / 7) as f32);
        // Five-week months get roomier rows than six-week ones.
        let r = Rect::new(left + col * cell, 94.0 + row * (room / rows as f32), cell, 2.0 * size);
        let (number, color, today) = if slot < first {
            (previous_days - first + slot + 1, rgba(0xffffff, 0.22), false)
        } else if slot >= first + days {
            (slot - first - days + 1, rgba(0xffffff, 0.22), false)
        } else {
            let day = slot - first + 1;
            let weekend = slot % 7 >= 5;
            (day, if weekend { grey } else { white }, day == now.wDay)
        };
        if today {
            p.circle(r.x + cell / 2.0, r.y + size, size, red);
        }
        let color = if today { rgba(ALWAYS_WHITE, 1.0) } else { color };
        if slot >= first && slot < first + days && agenda.busy(first_day + (slot - first) as i64) {
            p.circle(r.x + cell / 2.0, r.y + 2.0 * size - 2.0, 1.7, if today { color } else { rgba(themes::now().accent, 1.0) });
        }
        p.text(&number.to_string(), r, if size < 14.0 { 11.5 } else { 12.0 }, today, color, Align::Center, TEXT, false);
    }
    if let Some(e) = next {
        let r = Rect::new(14.0, 260.0, 232.0, 32.0);
        p.round(r, 10.0, rgba(0xffffff, 0.07));
        p.round(Rect::new(r.x + 9.0, r.y + 8.0, 3.0, 16.0), 1.5, rgba(themes::now().accent, 1.0));
        let when = e.when(moment);
        let wide = p.measure(&when, 11.5, false) + 4.0;
        p.text(&when, Rect::new(r.x + r.w - 10.0 - wide, r.y, wide, r.h), 11.5, false, grey, Align::Right, TEXT, false);
        p.text(&e.title, Rect::new(r.x + 20.0, r.y, r.w - 36.0 - wide, r.h), 12.0, true, white, Align::Left, TEXT, false);
    }
}

fn now_playing(p: &Painter, media: &Media, hover: Option<Hit>) {
    let white = rgba(0xffffff, 1.0);
    let grey = rgba(GREY, 1.0);
    let (w, h) = SIZES[1];
    if !media.has_song() {
        p.text("\u{E8D6}", Rect::new(0.0, 30.0, w, 50.0), 28.0, false, grey, Align::Center, ICONS, false);
        p.text("Nothing playing", Rect::new(0.0, h - 60.0, w, 24.0), 13.0, false, grey, Align::Center, TEXT, false);
        return;
    }
    let accent = rgba(media.accent(), 1.0);
    // A wash of the album colour across the top of the card.
    p.gradient(Rect::new(0.0, 0.0, w, h), 24.0, rgba(media.accent(), 0.22), rgba(media.accent(), 0.0));
    p.art(media.art.as_ref(), Rect::new(16.0, 16.0, 62.0, 62.0), 13.0);
    p.text(&media.title, Rect::new(90.0, 24.0, 154.0, 24.0), 13.5, true, white, Align::Left, TEXT, false);
    p.text(&media.artist, Rect::new(90.0, 47.0, 154.0, 20.0), 12.0, false, grey, Align::Left, TEXT, false);
    if media.length > 0.0 {
        let at = media.position();
        let bar = seek_bar();
        let thickness = if hover == Some(Hit::Seek) { 7.0 } else { 4.0 };
        p.bar(Rect::new(bar.x, 92.0 - thickness / 2.0, bar.w, thickness), (at / media.length) as f32, accent);
        p.text(&clock_time(at), Rect::new(18.0, 98.0, 40.0, 16.0), 10.0, false, grey, Align::Left, TEXT, false);
        p.text(&clock_time(media.length), Rect::new(w - 58.0, 98.0, 40.0, 16.0), 10.0, false, grey, Align::Right, TEXT, false);
    }
    for (hit, left) in CONTROLS {
        let r = control(left);
        let hovered = hover == Some(hit);
        if hit == Hit::Play {
            p.circle(r.x + 18.0, r.y + 18.0, if hovered { 18.5 } else { 17.0 }, white);
            let icon = if media.playing { "\u{F8AE}" } else { "\u{F5B0}" };
            p.text(icon, r, 14.0, false, rgba(pick(0x000000, ALWAYS_WHITE), 1.0), Align::Center, ICONS, false);
        } else {
            if hovered {
                p.circle(r.x + 18.0, r.y + 18.0, 17.0, rgba(0xffffff, 0.16));
            }
            let icon = if hit == Hit::Previous { "\u{F8AC}" } else { "\u{F8AD}" };
            p.text(icon, r, 15.0, false, white, Align::Center, ICONS, false);
        }
    }
}

fn system_rings(p: &Painter, stats: &Stats) {
    let white = rgba(0xffffff, 1.0);
    let grey = rgba(GREY, 1.0);
    let used = format!("{:.1} GB", stats.used_gb);
    let gauges = [(70.0, stats.cpu, "CPU", String::new(), themes::now().second), (190.0, stats.memory, "Memory", used, themes::now().accent)];
    for (x, percent, name, detail, color) in gauges {
        p.ring(x, 56.0, 36.0, 8.0, percent as f32 / 100.0, rgba(color, 1.0));
        p.text(&format!("{percent}%"), Rect::new(x - 34.0, 40.0, 68.0, 32.0), 16.0, true, white, Align::Center, TEXT, false);
        let label = if detail.is_empty() { name.to_string() } else { format!("{name} · {detail}") };
        p.text(&label, Rect::new(x - 60.0, 105.0, 120.0, 20.0), 11.0, false, grey, Align::Center, TEXT, false);
    }
}

fn notes_card(p: &Painter, notes: &str) {
    let (w, h) = SIZES[3];
    let yellow = rgba(0xffd60a, 1.0);
    let grey = rgba(GREY, 1.0);
    let white = rgba(0xffffff, 1.0);
    p.round(Rect::new(20.0, 18.0, 4.0, 14.0), 2.0, yellow);
    p.text("Notes", Rect::new(32.0, 14.0, 180.0, 22.0), 13.0, true, yellow, Align::Left, TEXT, false);
    p.text("\u{E70F}", Rect::new(w - 40.0, 14.0, 22.0, 22.0), 12.0, false, grey, Align::Center, ICONS, false);
    if notes.trim().is_empty() {
        p.text("Click to write a note.", Rect::new(20.0, 46.0, w - 40.0, h - 60.0), 13.0, false, grey, Align::Left, TEXT, true);
    } else if notes.lines().any(|l| checkbox(l).is_some()) {
        for (row, line) in notes.lines().take(5).enumerate() {
            let y = 44.0 + row as f32 * LINE;
            match checkbox(line) {
                Some((done, text)) => {
                    let square = Rect::new(20.0, y + 4.0, 14.0, 14.0);
                    if done {
                        p.round(square, 4.0, yellow);
                        p.text("\u{E73E}", square, 10.0, false, rgba(0x000000, 1.0), Align::Center, ICONS, false);
                    } else {
                        p.outline(square, 4.0, grey);
                    }
                    p.text(text, Rect::new(42.0, y, w - 62.0, LINE), 13.0, false, if done { grey } else { white }, Align::Left, TEXT, false);
                }
                None => p.text(line, Rect::new(20.0, y, w - 40.0, LINE), 13.0, false, white, Align::Left, TEXT, false),
            }
        }
    } else {
        p.text(notes, Rect::new(20.0, 46.0, w - 40.0, h - 60.0), 13.0, false, white, Align::Left, TEXT, true);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(p: &Painter, kind: usize, media: &Media, stats: &Stats, now: &SYSTEMTIME, agenda: &Agenda, notes: &str, hover: Option<Hit>) {
    let (w, h) = SIZES[kind];
    p.offset(MARGIN, MARGIN);
    card(p, w, h);
    match kind {
        0 => month(p, now, agenda),
        1 => now_playing(p, media, hover),
        2 => system_rings(p, stats),
        _ => notes_card(p, notes),
    }
}
