//! The island at the top of the screen. Coordinates are device independent pixels.
use crate::audio;
use crate::draw::*;
use crate::system::{self, Media, Stats};
use windows::Win32::Foundation::SYSTEMTIME;

pub const WIDTH: f32 = 440.0;
pub const HEIGHT: f32 = 244.0;

const GREY: u32 = 0x8e8e93;
const OPEN_W: f32 = 400.0;
const LEFT: f32 = (WIDTH - OPEN_W) / 2.0;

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
    speed_w: f32,
    speed_h: f32,
    pub hover: Option<Hit>,
}

pub const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];

pub fn volume_bar(has_song: bool) -> Rect {
    Rect::new(LEFT + 52.0, if has_song { 166.0 } else { 78.0 }, OPEN_W - 120.0, 24.0)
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
        Island { open: false, w: 104.0, h: 30.0, speed_w: 0.0, speed_h: 0.0, hover: None }
    }

    fn target(&self, media: &Media) -> (f32, f32) {
        if self.open {
            (OPEN_W, if media.has_song() { 226.0 } else { 138.0 })
        } else if media.playing {
            (268.0, 34.0)
        } else {
            (104.0, 30.0)
        }
    }

    /// Moves one spring step. Returns true while still moving.
    pub fn step(&mut self, media: &Media) -> bool {
        let (tw, th) = self.target(media);
        self.speed_w = (self.speed_w + (tw - self.w) * 0.16) * 0.64;
        self.speed_h = (self.speed_h + (th - self.h) * 0.16) * 0.64;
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
        Rect::new((WIDTH - self.w) / 2.0, 3.0, self.w, self.h)
    }

    fn buttons(&self, media: &Media) -> Vec<(Hit, Rect)> {
        let mut v = Vec::new();
        if !self.open {
            return v;
        }
        if media.has_song() {
            let middle = WIDTH / 2.0;
            v.push((Hit::Previous, Rect::new(middle - 74.0, 122.0, 36.0, 36.0)));
            v.push((Hit::Play, Rect::new(middle - 20.0, 120.0, 40.0, 40.0)));
            v.push((Hit::Next, Rect::new(middle + 38.0, 122.0, 36.0, 36.0)));
        }
        let bar = volume_bar(media.has_song());
        v.push((Hit::Mute, Rect::new(LEFT + 14.0, bar.y - 4.0, 32.0, 32.0)));
        v.push((Hit::Volume, bar));
        v
    }

    pub fn hit(&self, media: &Media, x: f32, y: f32) -> Option<Hit> {
        self.buttons(media).into_iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| h)
    }

    pub fn draw(&self, p: &Painter, media: &Media, stats: &Stats, now: &SYSTEMTIME, seconds: f32) {
        let body = self.body();
        let radius = if self.h < 44.0 { self.h / 2.0 } else { 32.0 };
        p.round(body, radius, rgba(0x000000, 1.0));
        p.clip(body);
        let time = format!("{:02}:{:02}", now.wHour, now.wMinute);
        let white = rgba(0xffffff, 1.0);
        let grey = rgba(GREY, 1.0);
        let accent = rgba(media.accent(), 1.0);
        let lit = media.has_song() && (self.open || media.playing);
        if lit {
            if let Some(blur) = &media.blur {
                // Gently breathes while the music plays.
                let pulse = if media.playing { 0.05 * (seconds * 1.6).sin() } else { 0.0 };
                p.wash(blur, body, radius, 0.72 + pulse);
                p.gradient(body, radius, rgba(0x000000, 0.22), rgba(0x000000, 0.68));
            }
        }
        let edge = Rect::new(body.x + 0.75, body.y + 0.75, body.w - 1.5, body.h - 1.5);
        let edge_color = if lit { rgba(media.accent(), 0.65) } else { rgba(0xffffff, 0.12) };
        p.outline(edge, radius, edge_color);
        let soft = if lit { rgba(0xffffff, 0.72) } else { grey };

        if self.open && self.w > 300.0 {
            // Fade the contents in as the island finishes growing.
            p.opacity.set(((self.w - 300.0) / (OPEN_W - 300.0)).clamp(0.0, 1.0));
            let date = format!("{}, {} {}", DAYS[now.wDayOfWeek as usize % 7], now.wDay, MONTHS[(now.wMonth as usize + 11) % 12]);
            if media.has_song() {
                p.art(media.art.as_ref(), Rect::new(LEFT + 20.0, 20.0, 66.0, 66.0), 14.0);
                p.text(&media.title, Rect::new(LEFT + 100.0, 28.0, 238.0, 24.0), 15.0, true, white, Align::Left, TEXT, false);
                p.text(&media.artist, Rect::new(LEFT + 100.0, 52.0, 238.0, 20.0), 12.5, false, soft, Align::Left, TEXT, false);
                p.equalizer(LEFT + 354.0, 40.0, 24.0, audio::levels(), accent);
                if media.length > 0.0 {
                    let at = media.position();
                    p.text(&clock_time(at), Rect::new(LEFT + 20.0, 94.0, 44.0, 18.0), 10.5, false, soft, Align::Left, TEXT, false);
                    p.bar(Rect::new(LEFT + 66.0, 101.0, OPEN_W - 132.0, 4.0), (at / media.length) as f32, accent);
                    p.text(&clock_time(media.length), Rect::new(LEFT + OPEN_W - 64.0, 94.0, 44.0, 18.0), 10.5, false, soft, Align::Right, TEXT, false);
                }
            } else {
                p.text(&time, Rect::new(LEFT + 22.0, 14.0, 150.0, 48.0), 34.0, true, white, Align::Left, TEXT, false);
                p.text(&date, Rect::new(LEFT + 150.0, 20.0, 228.0, 36.0), 13.0, false, soft, Align::Right, TEXT, false);
            }

            let (level, muted) = system::volume();
            for (hit, r) in self.buttons(media) {
                let hovered = self.hover == Some(hit);
                match hit {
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
                        p.text(icon, r, 16.0, false, rgba(0x000000, 1.0), Align::Center, ICONS, false);
                    }
                    _ => {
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
                }
            }

            let footer = body.y + self.h.min(self.target(media).1) - 30.0;
            let left = if media.has_song() { format!("{date}  ·  {time}") } else { "Notch".to_string() };
            p.text(&left, Rect::new(LEFT + 22.0, footer, 220.0, 22.0), 11.0, false, soft, Align::Left, TEXT, false);
            let right = format!("CPU {}%   ·   RAM {}%", stats.cpu, stats.memory);
            p.text(&right, Rect::new(LEFT + 160.0, footer, 218.0, 22.0), 11.0, false, soft, Align::Right, TEXT, false);
            p.opacity.set(1.0);
        } else if media.playing && self.w > 190.0 {
            let middle = body.y + body.h / 2.0;
            p.art(media.art.as_ref(), Rect::new(body.x + 6.0, middle - 12.0, 24.0, 24.0), 12.0);
            p.text(&media.title, Rect::new(body.x + 40.0, body.y, body.w - 78.0, body.h), 12.0, true, white, Align::Left, TEXT, false);
            p.equalizer(body.x + body.w - 32.0, middle, 20.0, audio::levels(), accent);
        } else if !self.open {
            p.text(&time, body, 13.5, true, white, Align::Center, TEXT, false);
        }
        p.unclip();
    }
}
