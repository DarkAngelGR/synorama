//! Desktop widgets: calendar, now playing, system and notes.
use crate::draw::*;
use crate::island::{DAYS, MONTHS};
use crate::system::{Media, Stats};
use windows::Win32::Foundation::SYSTEMTIME;

pub const NAMES: [&str; 4] = ["Clock and calendar", "Now playing", "System", "Quick notes"];
pub const SIZES: [(f32, f32); 4] = [(260.0, 294.0), (260.0, 112.0), (260.0, 124.0), (260.0, 170.0)];

const GREY: u32 = 0x98989f;

#[derive(Clone, Copy, PartialEq)]
pub enum Hit {
    Previous,
    Play,
    Next,
    Notes,
}

pub fn hit(kind: usize, x: f32, y: f32) -> Option<Hit> {
    match kind {
        1 => [(Hit::Previous, 72.0), (Hit::Play, 114.0), (Hit::Next, 156.0)]
            .into_iter()
            .find(|(_, left)| Rect::new(*left, 72.0, 32.0, 30.0).contains(x, y))
            .map(|(h, _)| h),
        // The title bar of the notes widget stays free for dragging.
        3 if y > 36.0 => Some(Hit::Notes),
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

pub fn draw(p: &Painter, kind: usize, media: &Media, stats: &Stats, now: &SYSTEMTIME, notes: &str) {
    let (w, h) = SIZES[kind];
    let white = rgba(0xffffff, 1.0);
    let grey = rgba(GREY, 1.0);
    let accent = rgba(0x0a84ff, 1.0);
    p.round(Rect::new(0.0, 0.0, w, h), 20.0, rgba(0x161618, 0.82));
    p.outline(Rect::new(0.5, 0.5, w - 1.0, h - 1.0), 20.0, rgba(0xffffff, 0.12));
    let label = |text: &str| p.text(text, Rect::new(18.0, 10.0, 220.0, 20.0), 11.0, true, grey, Align::Left, TEXT, false);

    match kind {
        0 => {
            let time = format!("{:02}:{:02}", now.wHour, now.wMinute);
            p.text(&time, Rect::new(18.0, 10.0, 224.0, 52.0), 44.0, true, white, Align::Left, TEXT, false);
            let date = format!("{}, {} {}", DAYS[now.wDayOfWeek as usize % 7], now.wDay, MONTHS[(now.wMonth as usize + 11) % 12]);
            p.text(&date, Rect::new(20.0, 62.0, 224.0, 20.0), 13.0, false, grey, Align::Left, TEXT, false);
            let cell = 32.0;
            for (i, d) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
                p.text(d, Rect::new(18.0 + i as f32 * cell, 94.0, cell, 20.0), 11.0, true, grey, Align::Center, TEXT, false);
            }
            // Column (Monday = 0) of the first day of this month.
            let today_column = (now.wDayOfWeek + 6) % 7;
            let first = (today_column + 35 - (now.wDay - 1)) % 7;
            for day in 1..=days_in(now.wMonth, now.wYear) {
                let slot = first + day - 1;
                let (col, row) = ((slot % 7) as f32, (slot / 7) as f32);
                let r = Rect::new(18.0 + col * cell, 116.0 + row * 28.0, cell, 26.0);
                if day == now.wDay {
                    p.circle(r.x + cell / 2.0, r.y + 13.0, 13.0, accent);
                }
                p.text(&day.to_string(), r, 12.0, day == now.wDay, white, Align::Center, TEXT, false);
            }
        }
        1 => {
            if media.has_song() {
                p.art(media.art.as_ref(), Rect::new(16.0, 16.0, 46.0, 46.0));
                p.text(&media.title, Rect::new(74.0, 18.0, 170.0, 22.0), 13.0, true, white, Align::Left, TEXT, false);
                p.text(&media.artist, Rect::new(74.0, 40.0, 170.0, 18.0), 12.0, false, grey, Align::Left, TEXT, false);
                let play = if media.playing { "\u{E769}" } else { "\u{E768}" };
                for (icon, x) in [("\u{E892}", 72.0), (play, 114.0), ("\u{E893}", 156.0)] {
                    p.text(icon, Rect::new(x, 72.0, 32.0, 30.0), 15.0, false, white, Align::Center, ICONS, false);
                }
            } else {
                p.text("Nothing playing", Rect::new(0.0, 0.0, w, h), 13.0, false, grey, Align::Center, TEXT, false);
            }
        }
        2 => {
            label("SYSTEM");
            let memory = format!("{:.1} / {:.0} GB", stats.used_gb, stats.total_gb);
            let rows = [("CPU", stats.cpu, format!("{}%", stats.cpu)), ("Memory", stats.memory, memory)];
            for (i, (name, percent, value)) in rows.into_iter().enumerate() {
                let y = 36.0 + i as f32 * 40.0;
                p.text(name, Rect::new(18.0, y, 100.0, 18.0), 12.0, false, white, Align::Left, TEXT, false);
                p.text(&value, Rect::new(122.0, y, 120.0, 18.0), 12.0, false, grey, Align::Right, TEXT, false);
                p.round(Rect::new(18.0, y + 22.0, 224.0, 6.0), 3.0, rgba(0x3a3a3c, 1.0));
                p.round(Rect::new(18.0, y + 22.0, (224.0 * percent as f32 / 100.0).max(6.0), 6.0), 3.0, accent);
            }
        }
        _ => {
            label("NOTES");
            let (text, color) = if notes.trim().is_empty() { ("Click to write a note.", grey) } else { (notes, white) };
            p.text(text, Rect::new(18.0, 36.0, 224.0, h - 50.0), 13.0, false, color, Align::Left, TEXT, true);
        }
    }
}
