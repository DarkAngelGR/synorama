//! Pictures for the README (--pictures folder). Everything in them is made up.
use crate::draw::{Factories, Rect, Surface};
use crate::island::{self, Island};
use crate::pages::{Extras, Page};
use crate::system::{Media, Stats};
use crate::{calendar, library, mixer, online, scenes, settings, themes, widgets, Config};
use windows::core::*;
use windows::Win32::Foundation::SYSTEMTIME;

const SCALE: f32 = 1.5;

struct Canvas {
    pixels: Vec<u32>,
    w: i32,
    h: i32,
}

impl Canvas {
    fn new(scene: u32, w: f32, h: f32) -> Canvas {
        let (w, h) = ((w * SCALE) as i32, (h * SCALE) as i32);
        Canvas { pixels: scenes::still(scene, w, h, themes::now().scene.as_ref().unwrap_or(&scenes::USUAL)), w, h }
    }

    /// Lays a surface on top. Its colours are already multiplied by how solid they are.
    fn place(&mut self, pixels: &[u32], width: i32, x: f32, y: f32) {
        let (x, y) = ((x * SCALE) as i32, (y * SCALE) as i32);
        for (i, top) in pixels.iter().enumerate() {
            let (px, py) = (x + i as i32 % width, y + i as i32 / width);
            if px < 0 || py < 0 || px >= self.w || py >= self.h {
                continue;
            }
            let under = &mut self.pixels[(py * self.w + px) as usize];
            let rest = 255 - (top >> 24);
            let mix = |s: u32| ((top >> s & 255) + (*under >> s & 255) * rest / 255).min(255) << s;
            *under = mix(0) | mix(8) | mix(16) | 255 << 24;
        }
    }

    fn copy(&mut self, from: &Canvas, x: f32, y: f32) {
        let (x, y) = ((x * SCALE) as usize, (y * SCALE) as usize);
        for (row, line) in from.pixels.chunks(from.w as usize).enumerate() {
            let at = (y + row) * self.w as usize + x;
            self.pixels[at..at + line.len()].copy_from_slice(line);
        }
    }

    fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        let len = self.pixels.len() * 4;
        let mut out = b"BM".to_vec();
        for v in [(len + 54) as u32, 0, 54, 40, self.w as u32, (-self.h) as u32, 1 | (32 << 16), 0, len as u32, 0, 0, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend(self.pixels.iter().flat_map(|p| p.to_le_bytes()));
        std::fs::write(path, out)
    }
}

fn extras() -> Extras {
    let mut e = Extras { clips_on: true, ..Default::default() };
    for text in ["Dinner at 8, bring the good bread", "https://example.com/holiday/plans", "#7b3fe4", "let total = items.iter().sum();", "Eggs, milk, lemons"] {
        e.clips.add(text.into());
    }
    e.mixer.devices = [("Headphones", true), ("Speakers", false)].map(|(name, current)| mixer::Device { id: String::new(), name: name.into(), current }).into();
    e.mixer.apps = [("Music", 0.8, false), ("Browser", 0.45, false), ("Game", 0.6, true)].map(|(name, level, muted)| mixer::AppVolume { name: name.into(), level, muted }).into();
    e.online.town = Some(online::Town { name: "Lisbon, Portugal".into(), ..Default::default() });
    let day = |weekday, code, high, low| online::Day { weekday, code, high, low };
    e.online.weather = Some(online::Weather {
        now: 16.4,
        feels: 15.8,
        wind: 11.0,
        code: 2,
        daylight: true,
        rain: 10.0,
        days: vec![day(5, 2, 17.0, 9.0), day(6, 0, 18.2, 9.6), day(0, 1, 16.9, 8.8), day(1, 61, 13.4, 8.1), day(2, 3, 14.2, 7.5), day(3, 0, 16.0, 7.9)],
    });
    e.online.lyrics_on = true;
    e.online.at = 12.0;
    e.online.lyrics = online::Lyrics::Timed(["The harbour lights are going out", "One boat still on the water", "And the whole sky leaning in", "Like it has something to say", "Stay a little longer"].iter().enumerate().map(|(i, l)| (i as f64 * 5.0, l.to_string())).collect());
    e.library = library::Library::sample();
    e
}

pub fn make(folder: &std::path::Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let f = Factories::new()?;
    let mut media = Media::sample(&f);
    let mut stats = Stats::default();
    stats.refresh();
    std::thread::sleep(std::time::Duration::from_millis(400));
    stats.refresh();
    let time = SYSTEMTIME { wYear: 2027, wMonth: 1, wDayOfWeek: 5, wDay: 1, wHour: 20, wMinute: 24, ..Default::default() };
    let mut extras = extras();
    extras.online.agenda = calendar::Agenda::sample(calendar::wall(&time));
    let px = |v: f32| (v * SCALE).round() as i32;

    let pill = |media: &Media, page: Page, open: bool| -> Result<Vec<u32>> {
        let mut island = Island::new();
        island.open = open;
        island.show_page(page);
        island.settle(media);
        let s = Surface::new(&f, px(island::WIDTH), px(island::HEIGHT), SCALE)?;
        s.paint(&f, |p| island.draw(p, media, &extras, &stats, &time, 1.3));
        if open && page == Page::Home {
            // The music bars, which are flat while nothing is heard.
            let area = Rect::new(island::LEFT + 352.0, 28.0, 24.0, 24.0);
            s.bars(&s.behind(area), [0.9, 0.55, 0.75, 0.4], media.accent());
        }
        Ok(s.pixels())
    };
    let widget = |media: &Media, kind: usize| -> Result<Vec<u32>> {
        let (w, h) = widgets::SIZES[kind];
        let s = Surface::new(&f, px(w + 2.0 * widgets::MARGIN), px(h + 2.0 * widgets::MARGIN), SCALE)?;
        s.paint(&f, |p| widgets::draw(p, kind, media, &stats, &time, &extras.online.agenda, "- [x] water the plants\n- [ ] call grandma\n- [ ] film night, Friday", None));
        Ok(s.pixels())
    };
    let window = |media: &Media, section: usize| -> Result<Vec<u32>> {
        let config = Config::load(1920, 1.0);
        let view = settings::View { section, stills: settings::stills(&f, SCALE, &scenes::USUAL), ..Default::default() };
        let facts = settings::Facts { config: &config, startup: true, keys_ok: [true; 2], accent: media.accent(), library: &extras.library, newer: None, looked: "", installed: true, calendar: "" };
        let s = Surface::new(&f, px(settings::W + 2.0 * settings::MARGIN), px(settings::H + 2.0 * settings::MARGIN), SCALE)?;
        s.paint(&f, |p| settings::draw(p, &view, &facts));
        Ok(s.pixels())
    };
    let island_w = px(island::WIDTH);

    let mut c = Canvas::new(2, 1280.0, 720.0);
    c.place(&pill(&media, Page::Home, true)?, island_w, (1280.0 - island::WIDTH) / 2.0, 0.0);
    for (kind, y) in [(0, 30.0), (2, 350.0), (3, 504.0)] {
        c.place(&widget(&media, kind)?, px(widgets::SIZES[kind].0 + 2.0 * widgets::MARGIN), 1280.0 - 260.0 - 40.0 - widgets::MARGIN, y - widgets::MARGIN);
    }
    c.save(&folder.join("desktop.bmp"))?;

    let mut c = Canvas::new(1, 960.0, 800.0);
    for (i, page) in [Page::Lyrics, Page::Weather, Page::Sound, Page::Clipboard, Page::Agenda, Page::Library].into_iter().enumerate() {
        c.place(&pill(&media, page, true)?, island_w, 26.0 + (i % 2) as f32 * 468.0, 18.0 + (i / 2) as f32 * 258.0);
    }
    c.save(&folder.join("pages.bmp"))?;

    for (name, section, scene) in [("wallpapers", settings::WALLPAPER, 3), ("taskbar", settings::TASKBAR, 2)] {
        let mut c = Canvas::new(scene, 800.0, 540.0);
        c.place(&window(&media, section)?, px(settings::W + 2.0 * settings::MARGIN), 66.0, 36.0);
        c.save(&folder.join(format!("{name}.bmp")))?;
    }

    // The light look, with the same things in it.
    themes::choose(1, || true);
    let mut c = Canvas::new(1, 1216.0, 360.0);
    c.place(&pill(&media, Page::Home, true)?, island_w, 8.0, 64.0);
    c.place(&pill(&media, Page::Agenda, true)?, island_w, 432.0, 64.0);
    c.place(&widget(&media, 0)?, px(widgets::SIZES[0].0 + 2.0 * widgets::MARGIN), 892.0, 14.0);
    c.save(&folder.join("light.bmp"))?;

    // One desktop in six themes.
    let mut all = Canvas::new(1, 1520.0, 1080.0);
    for (i, (theme, scene)) in [(4, 2), (6, 1), (5, 1), (9, 3), (13, 1), (14, 1)].into_iter().enumerate() {
        themes::choose(theme, || false);
        (media.chosen, media.themed) = (Some(themes::now().accent), true);
        let mut c = Canvas::new(scene, 760.0, 360.0);
        c.place(&pill(&media, Page::Home, true)?, island_w, 6.0, 52.0);
        c.place(&widget(&media, 0)?, px(widgets::SIZES[0].0 + 2.0 * widgets::MARGIN), 760.0 - 260.0 - 2.0 * widgets::MARGIN, 14.0);
        all.copy(&c, (i % 2) as f32 * 760.0, (i / 2) as f32 * 360.0);
    }
    all.save(&folder.join("themes.bmp"))?;
    Ok(())
}
