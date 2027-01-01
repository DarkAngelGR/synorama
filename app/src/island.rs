//! The island at the top of the screen. Coordinates are device independent pixels.
use crate::draw::*;
use crate::system::{self, Media, Stats};
use windows::Win32::Foundation::SYSTEMTIME;

pub const WIDTH: f32 = 440.0;
pub const HEIGHT: f32 = 220.0;

const GREY: u32 = 0x98989f;

#[derive(Clone, Copy, PartialEq)]
pub enum Hit {
    Previous,
    Play,
    Next,
    Mute,
    Volume,
}

pub struct Island {
    pub open: bool,
    w: f32,
    h: f32,
    pub hover: Option<Hit>,
}

pub const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];

pub const VOLUME_BAR: Rect = Rect::new(66.0, 113.0, 300.0, 22.0);

impl Island {
    pub fn new() -> Island {
        Island { open: false, w: 96.0, h: 28.0, hover: None }
    }

    fn target(&self, media: &Media) -> (f32, f32) {
        if self.open {
            (408.0, if media.has_song() { 188.0 } else { 130.0 })
        } else if media.playing {
            (260.0, 30.0)
        } else {
            (96.0, 28.0)
        }
    }

    /// Moves one animation step. Returns true while still moving.
    pub fn step(&mut self, media: &Media) -> bool {
        let (tw, th) = self.target(media);
        self.w += (tw - self.w) * 0.28;
        self.h += (th - self.h) * 0.28;
        if (tw - self.w).abs() < 0.5 && (th - self.h).abs() < 0.5 {
            self.w = tw;
            self.h = th;
            return false;
        }
        true
    }

    pub fn settle(&mut self, media: &Media) {
        (self.w, self.h) = self.target(media);
    }

    pub fn body(&self) -> Rect {
        Rect::new((WIDTH - self.w) / 2.0, 2.0, self.w, self.h)
    }

    fn buttons(&self, media: &Media) -> Vec<(Hit, Rect)> {
        let mut v = Vec::new();
        if !self.open {
            return v;
        }
        let shift = if media.has_song() { 0.0 } else { -58.0 };
        if media.has_song() {
            v.push((Hit::Previous, Rect::new(300.0, 62.0, 32.0, 30.0)));
            v.push((Hit::Play, Rect::new(336.0, 62.0, 32.0, 30.0)));
            v.push((Hit::Next, Rect::new(372.0, 62.0, 32.0, 30.0)));
        }
        v.push((Hit::Mute, Rect::new(28.0, 109.0 + shift, 32.0, 30.0)));
        v.push((Hit::Volume, Rect { y: VOLUME_BAR.y + shift, ..VOLUME_BAR }));
        v
    }

    pub fn hit(&self, media: &Media, x: f32, y: f32) -> Option<Hit> {
        self.buttons(media).into_iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| h)
    }

    pub fn draw(&self, p: &Painter, media: &Media, stats: &Stats, now: &SYSTEMTIME) {
        let body = self.body();
        let radius = if self.h < 40.0 { self.h / 2.0 } else { 26.0 };
        p.round(body, radius, rgba(0x000000, 1.0));
        p.outline(Rect::new(body.x + 0.5, body.y + 0.5, body.w - 1.0, body.h - 1.0), radius, rgba(0xffffff, 0.15));
        p.clip(body);
        let time = format!("{:02}:{:02}", now.wHour, now.wMinute);
        let white = rgba(0xffffff, 1.0);
        let grey = rgba(GREY, 1.0);
        if self.open && self.w > 340.0 {
            let date = format!("{}, {} {}", DAYS[now.wDayOfWeek as usize % 7], now.wDay, MONTHS[(now.wMonth as usize + 11) % 12]);
            p.text(&date, Rect::new(34.0, 14.0, 250.0, 30.0), 13.0, false, grey, Align::Left, TEXT, false);
            p.text(&time, Rect::new(256.0, 12.0, 150.0, 32.0), 24.0, true, white, Align::Right, TEXT, false);
            if media.has_song() {
                p.art(media.art.as_ref(), Rect::new(34.0, 54.0, 46.0, 46.0));
                p.text(&media.title, Rect::new(92.0, 57.0, 200.0, 20.0), 13.0, true, white, Align::Left, TEXT, false);
                p.text(&media.artist, Rect::new(92.0, 77.0, 200.0, 18.0), 12.0, false, grey, Align::Left, TEXT, false);
            }
            let (level, muted) = system::volume();
            for (hit, r) in self.buttons(media) {
                if hit == Hit::Volume {
                    let bar = Rect::new(r.x, r.y + 8.0, r.w, 6.0);
                    p.round(bar, 3.0, rgba(0x3a3a3c, 1.0));
                    p.round(Rect { w: (bar.w * level).max(6.0), ..bar }, 3.0, rgba(0xffffff, if muted { 0.35 } else { 1.0 }));
                    let label = if muted { "Muted".to_string() } else { format!("{}%", (level * 100.0).round()) };
                    p.text(&label, Rect::new(360.0, r.y, 46.0, r.h), 12.0, false, grey, Align::Right, TEXT, false);
                    continue;
                }
                if self.hover == Some(hit) {
                    p.round(r, 14.0, rgba(0xffffff, 0.2));
                }
                let icon = match hit {
                    Hit::Previous => "\u{E892}",
                    Hit::Play if media.playing => "\u{E769}",
                    Hit::Play => "\u{E768}",
                    Hit::Next => "\u{E893}",
                    _ if muted => "\u{E74F}",
                    _ => "\u{E767}",
                };
                p.text(icon, r, 14.0, false, white, Align::Center, ICONS, false);
            }
            let line = format!("CPU {}%      Memory {}%", stats.cpu, stats.memory);
            let y = if media.has_song() { 150.0 } else { 92.0 };
            p.text(&line, Rect::new(16.0, y, 408.0, 22.0), 12.0, false, grey, Align::Center, TEXT, false);
        } else if media.playing && self.w > 180.0 {
            p.art(media.art.as_ref(), Rect::new(body.x + 7.0, 7.0, 20.0, 20.0));
            p.text(&media.title, Rect::new(body.x + 35.0, 2.0, body.w - 90.0, 30.0), 12.0, false, white, Align::Left, TEXT, false);
            p.text(&time, Rect::new(body.x + body.w - 52.0, 2.0, 40.0, 30.0), 12.0, false, grey, Align::Right, TEXT, false);
        } else {
            p.text(&time, body, 13.0, true, white, Align::Center, TEXT, false);
        }
        p.unclip();
    }
}
