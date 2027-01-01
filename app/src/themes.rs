//! The looks Synorama can have. One table colours everything: island, widgets, windows, and if the
//! user likes, the built-in wallpapers and the taskbar.
use crate::scenes::Palette;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Theme {
    pub name: &'static str,
    pub light: bool,
    /// The island.
    pub pill: u32,
    /// Widgets and windows, from top to bottom.
    pub card: [u32; 2],
    pub window: [u32; 2],
    pub text: u32,
    pub soft: u32,
    /// Used when no song and no other choice decides, and for the second gauge.
    pub accent: u32,
    pub second: u32,
    /// Half see-through text becomes nearly solid.
    pub strong: bool,
    /// None: the wallpapers keep their own colours.
    pub scene: Option<Palette>,
}

/// Saved by number, so new ones go at the end.
pub const AS_WINDOWS: usize = 2;
pub static THEMES: [Theme; 15] = [
    Theme { name: "Dark", light: false, pill: 0x000000, card: [0x2a2a30, 0x121215], window: [0x232328, 0x151518], text: 0xffffff, soft: 0x8e8e93, accent: 0x0a84ff, second: 0x30d158, strong: false, scene: None },
    Theme { name: "Light", light: true, pill: 0xf7f7f9, card: [0xffffff, 0xeeeef2], window: [0xfbfbfd, 0xf0f0f4], text: 0x1c1c1e, soft: 0x66666b, accent: 0x0a84ff, second: 0x30d158, strong: false, scene: None },
    // Never shown itself: it becomes one of the two above.
    Theme { name: "As Windows", light: false, pill: 0x000000, card: [0x2a2a30, 0x121215], window: [0x232328, 0x151518], text: 0xffffff, soft: 0x8e8e93, accent: 0x0a84ff, second: 0x30d158, strong: false, scene: None },
    dark("Midnight", 0x070b1a, [0x1b2444, 0x0c1124], 0xe8edff, 0x8f9bc4, 0x7c9cff, 0x5fd3e8, [0x2b3f8f, 0x3f5fc0, 0x6c8cf0, 0x1a2a66]),
    dark("Ocean", 0x04141b, [0x10343f, 0x08191f], 0xe4f7fa, 0x86a9b1, 0x2ec4d6, 0x5be3a4, [0x0e5f78, 0x1b8a9c, 0x4fc3c7, 0x0b3a5c]),
    dark("Forest", 0x08130c, [0x1d3426, 0x0d1a12], 0xebf6ec, 0x8fa995, 0x6fcf7f, 0xd9c36a, [0x1f5a3a, 0x3c8050, 0x8aae5a, 0x12402f]),
    dark("Ember", 0x170a06, [0x3b2018, 0x1b0f0b], 0xfff0e8, 0xb59a8e, 0xff8a4c, 0xffc857, [0x7a2a2a, 0xb84a30, 0xf08a48, 0x4a1c34]),
    dark("Berry", 0x15081a, [0x38193f, 0x1a0c1f], 0xfcecff, 0xb095b8, 0xf06bc0, 0xa98bff, [0x5a2478, 0x9a3590, 0xe0609c, 0x371a5c]),
    dark("Mocha", 0x120d0a, [0x362a23, 0x1a1411], 0xf7efe7, 0xac9d91, 0xd9a679, 0xa9c08a, [0x5a4030, 0x84603f, 0xc09468, 0x35261f]),
    dark("Neon", 0x08060f, [0x1f1838, 0x0b0816], 0xf4f0ff, 0x9a92b8, 0x00e5ff, 0xff3da6, [0x4b1fb0, 0xc01f9a, 0xff4fa0, 0x0f4fb8]),
    Theme { strong: true, ..dark("Contrast", 0x000000, [0x000000, 0x000000], 0xffffff, 0xe6e6e6, 0xffe100, 0x00f0ff, [0x3a3a3a, 0x666666, 0xffe100, 0x1c1c1c]) },
    light("Sand", 0xfaf4ea, [0xfffaf2, 0xf1e7d6], 0x33291c, 0x75664f, 0xb0662a, 0x6f8a3a, [0xe9cfa4, 0xd9a877, 0xbf8058, 0xf2dfbf], [0x1a120c, 0x3a281c]),
    light("Mint", 0xeef8f3, [0xf8fffb, 0xdff0e7], 0x16302a, 0x52706a, 0x13805f, 0x2f7fa8, [0xa9dcc6, 0x74c2a8, 0x459c88, 0xcdeee0], [0x061713, 0x12352c]),
    light("Sky", 0xeff6fd, [0xfafdff, 0xdfebf7], 0x14263a, 0x53687f, 0x1f6fc9, 0x13867f, [0xa8cdf0, 0x76aee2, 0x4a86c6, 0xcfe4f8], [0x06101f, 0x132b4a]),
    light("Blossom", 0xfdf1f5, [0xfffafc, 0xf7e1e9], 0x3a1c28, 0x80596a, 0xc23a73, 0x7d5bbf, [0xf3bfd0, 0xe592b2, 0xc8678f, 0xfadbe6], [0x1a0812, 0x401c30]),
];

const fn base(name: &'static str, light: bool, pill: u32, card: [u32; 2], text: u32, soft: u32, accent: u32, second: u32, scene: Palette) -> Theme {
    Theme { name, light, pill, card, window: card, text, soft, accent, second, strong: false, scene: Some(scene) }
}

#[allow(clippy::too_many_arguments)]
const fn dark(name: &'static str, pill: u32, card: [u32; 2], text: u32, soft: u32, accent: u32, second: u32, waves: [u32; 4]) -> Theme {
    let scene = Palette { sky: [pill, card[0]], waves, night: [pill, card[1]], glow: [accent, second, waves[1]], tint: 0.35 };
    base(name, false, pill, card, text, soft, accent, second, scene)
}

/// Stars and northern lights need a night, also in a light theme.
#[allow(clippy::too_many_arguments)]
const fn light(name: &'static str, pill: u32, card: [u32; 2], text: u32, soft: u32, accent: u32, second: u32, waves: [u32; 4], night: [u32; 2]) -> Theme {
    let scene = Palette { sky: [card[0], card[1]], waves, night, glow: [waves[1], waves[2], second], tint: 0.35 };
    base(name, true, pill, card, text, soft, accent, second, scene)
}

static NOW: AtomicUsize = AtomicUsize::new(0);

/// The one in use.
pub fn now() -> &'static Theme {
    &THEMES[NOW.load(Ordering::Relaxed)]
}

/// Takes a saved number. `windows_light` is asked only if Windows decides.
pub fn choose(saved: usize, windows_light: impl FnOnce() -> bool) {
    let number = if saved == AS_WINDOWS { windows_light() as usize } else { saved.min(THEMES.len() - 1) };
    NOW.store(number, Ordering::Relaxed);
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    [16, 8, 0].iter().fold(0, |sum, s| {
        let (a, b) = ((a >> s & 255) as f32, (b >> s & 255) as f32);
        sum << 8 | (a + (b - a) * t).round() as u32
    })
}

impl Theme {
    /// Text in Windows' own controls, which cannot be half see-through.
    pub fn quiet(&self) -> u32 {
        mix(self.text, self.window[1], 0.25)
    }

    /// A colour for the taskbar. Windows decides whether its icons are white or black, so a light
    /// theme on a dark taskbar gives a deep shade, and the other way around a pale one.
    pub fn bar(&self, bar_light: bool) -> u32 {
        match (self.light, bar_light) {
            (false, false) | (true, true) => mix(self.card[1], self.accent, 0.12),
            (true, false) => mix(self.accent, 0x000000, 0.72),
            (false, true) => mix(self.accent, 0xffffff, 0.78),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How well one colour can be read on another, as the web's accessibility rules count it.
    fn contrast(a: u32, b: u32) -> f32 {
        let light = |c: u32| {
            let part = |s: u32| {
                let v = (c >> s & 255) as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_theme_can_be_read() {
        for t in &THEMES {
            for back in [t.pill, t.card[0], t.card[1], t.window[0], t.window[1]] {
                assert!(contrast(t.text, back) > 7.0, "{} text on {back:06x}", t.name);
                assert!(contrast(t.soft, back) > 4.2, "{} soft text on {back:06x}: {}", t.name, contrast(t.soft, back));
                let accent = crate::draw::readable(t.accent, t.light);
                assert!(contrast(accent, back) > 3.0, "{} accent on {back:06x}: {}", t.name, contrast(accent, back));
            }
            assert!(contrast(t.quiet(), t.window[1]) > 4.5, "{} windows", t.name);
            assert!(contrast(0xffffff, t.bar(false)) > 7.0, "{} white icons", t.name);
            assert!(contrast(0x000000, t.bar(true)) > 7.0, "{} black icons", t.name);
        }
    }

    #[test]
    fn names_are_short_and_different() {
        for (i, t) in THEMES.iter().enumerate() {
            assert!(t.name.len() <= 10 && THEMES[..i].iter().all(|o| o.name != t.name));
        }
    }
}
