//! Settings and notes, stored as plain text in %APPDATA%\Synorama.
use crate::keys::{self, Key};
use crate::library::{self, Server};
use crate::themes::THEMES;
use std::{fs, path::PathBuf};

pub const WIDGETS: usize = 4;

#[derive(Clone)]
pub struct Config {
    /// 0 = off, 1..=3 = built-in animation, 4 = the user's video, 5 = Wallpaper Engine
    pub wallpaper: u32,
    pub video: String,
    /// The project Wallpaper Engine was last asked to show.
    pub engine: String,
    /// How see-through the taskbar is, and what its settings were before Synorama.
    pub fade: usize,
    /// Blurs what is behind the taskbar, and gives it a colour: "", "accent", "theme" or "RRGGBB".
    pub blur: bool,
    pub colour: String,
    /// Only while no window fills the screen.
    pub fade_desktop: bool,
    pub taskbar: crate::taskbar::Before,
    pub widget_on: [bool; WIDGETS],
    pub widget_pos: [(i32, i32); WIDGETS],
    pub locked: bool,
    pub game_mode: bool,
    pub low_fps: bool,
    pub clipboard: bool,
    /// Battery and headphone messages on the island.
    pub alerts: bool,
    pub lyrics: bool,
    pub fahrenheit: bool,
    /// Name, latitude and longitude, or empty for no weather.
    pub town: String,
    pub shortcuts: bool,
    /// Opens the island, opens the clipboard history.
    pub keys: [Option<Key>; 2],
    /// Radarr and Sonarr. Their keys are encrypted.
    pub servers: [Server; 2],
    /// Which episodes of a requested show to get, in Sonarr's words.
    pub episodes: String,
    /// Say when a download is ready.
    pub ready: bool,
    /// A number in themes.rs, and whether the built-in wallpapers take its colours.
    pub theme: usize,
    pub paint: bool,
    /// "" = from the cover, "accent" = as Windows, "theme", or "RRGGBB"
    pub accent: String,
    pub size: usize,
    /// The calendar link, encrypted. Whoever has the link can read the calendar.
    pub calendar: String,
    /// Say when an event is about to start.
    pub remind: bool,
    /// Ask GitHub once a day for the number of the newest version. Then the day it was last asked,
    /// and the version the user has been told about.
    pub updates: bool,
    pub checked: i64,
    pub told: String,
    /// The first questions have been answered. Until then nothing is sent or remembered.
    pub welcomed: bool,
}

/// How large the island can be.
pub const ISLAND: [(&str, f32); 3] = [("Small", 0.85), ("Normal", 1.0), ("Large", 1.2)];

pub fn folder() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    let dir = base.join("Synorama");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn default_positions(screen_w: i32, scale: f32) -> [(i32, i32); WIDGETS] {
    let at = |v: f32| (v * scale).round() as i32;
    let x = screen_w - at(300.0);
    [(x, at(56.0)), (x - at(276.0), at(376.0)), (x, at(376.0)), (x, at(530.0))]
}

impl Config {
    pub fn load(screen_w: i32, scale: f32) -> Config {
        let text = fs::read_to_string(folder().join("config.ini")).ok();
        Self::from_text(screen_w, scale, text.as_deref())
    }

    fn from_text(screen_w: i32, scale: f32, text: Option<&str>) -> Config {
        let mut c = Config {
            wallpaper: 1,
            video: String::new(),
            engine: String::new(),
            fade: 0,
            fade_desktop: false,
            blur: false,
            colour: String::new(),
            taskbar: Default::default(),
            // Now playing starts off: the island already shows the song.
            widget_on: [true, false, true, true],
            widget_pos: default_positions(screen_w, scale),
            locked: false,
            game_mode: false,
            low_fps: false,
            clipboard: true,
            alerts: true,
            lyrics: true,
            fahrenheit: uses_fahrenheit(),
            town: String::new(),
            shortcuts: true,
            keys: keys::DEFAULTS,
            servers: Default::default(),
            episodes: "all".into(),
            ready: true,
            theme: 0,
            paint: true,
            accent: String::new(),
            size: 1,
            calendar: String::new(),
            remind: true,
            updates: true,
            checked: 0,
            told: String::new(),
            // Settings from before there was a welcome: this is no newcomer.
            welcomed: text.is_some(),
        };
        for line in text.unwrap_or_default().lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            match key {
                "wallpaper" => c.wallpaper = value.parse().unwrap_or(1),
                "video" => c.video = value.to_string(),
                "engine" => c.engine = value.to_string(),
                "fade" => c.fade = value.parse().unwrap_or(0),
                "blur" => c.blur = value == "1",
                "colour" => c.colour = value.to_string(),
                "fade_desktop" => c.fade_desktop = value == "1",
                "taskbar" => c.taskbar.0 = value.to_string(),
                "locked" => c.locked = value == "1",
                "game_mode" => c.game_mode = value == "1",
                "low_fps" => c.low_fps = value == "1",
                "clipboard" => c.clipboard = value == "1",
                "alerts" => c.alerts = value == "1",
                "lyrics" => c.lyrics = value == "1",
                "fahrenheit" => c.fahrenheit = value == "1",
                "town" => c.town = value.to_string(),
                "shortcuts" => c.shortcuts = value == "1",
                "key_island" => c.keys[keys::ISLAND] = Key::load(value),
                "key_clipboard" => c.keys[keys::CLIPBOARD] = Key::load(value),
                "episodes" => c.episodes = value.to_string(),
                "ready" => c.ready = value == "1",
                "theme" => c.theme = value.parse().unwrap_or(0).min(THEMES.len() - 1),
                "paint" => c.paint = value == "1",
                "accent" => c.accent = value.to_string(),
                "size" => c.size = value.parse().unwrap_or(1).min(ISLAND.len() - 1),
                "calendar" => c.calendar = value.to_string(),
                "remind" => c.remind = value == "1",
                "updates" => c.updates = value == "1",
                "checked" => c.checked = value.parse().unwrap_or(0),
                "told" => c.told = value.to_string(),
                "welcomed" => c.welcomed = value == "1",
                _ => {
                    for (i, name) in library::NAMES.iter().enumerate() {
                        let server = &mut c.servers[i];
                        match key.strip_prefix(&name.to_lowercase()) {
                            Some("") => server.address = value.to_string(),
                            Some("_key") => server.sealed = value.to_string(),
                            Some("_quality") => server.quality = value.parse().unwrap_or(0),
                            Some("_folder") => server.folder = value.to_string(),
                            _ => {}
                        }
                    }
                    for i in 0..WIDGETS {
                        if key == format!("on{i}") {
                            c.widget_on[i] = value == "1";
                        }
                        if key == format!("pos{i}") {
                            if let Some((a, b)) = value.split_once(',') {
                                if let (Ok(a), Ok(b)) = (a.parse(), b.parse()) {
                                    c.widget_pos[i] = (a, b);
                                }
                            }
                        }
                    }
                }
            }
        }
        c
    }

    fn text(&self) -> String {
        // A bad value must never write a second setting. Leave valid paths and '=' intact.
        fn value(s: &str) -> &str {
            if s.contains(char::is_control) { "" } else { s }
        }
        let mut out = format!(
            "wallpaper={}\nvideo={}\nlocked={}\ngame_mode={}\nlow_fps={}\nclipboard={}\nalerts={}\nlyrics={}\nfahrenheit={}\ntown={}\n",
            self.wallpaper, value(&self.video), self.locked as u8, self.game_mode as u8, self.low_fps as u8, self.clipboard as u8, self.alerts as u8, self.lyrics as u8, self.fahrenheit as u8, value(&self.town)
        );
        out += &format!("shortcuts={}\nkey_island={}\nkey_clipboard={}\n", self.shortcuts as u8, Key::save(self.keys[keys::ISLAND]), Key::save(self.keys[keys::CLIPBOARD]));
        out += &format!("engine={}\nfade={}\nfade_desktop={}\ntaskbar={}\n", value(&self.engine), self.fade, self.fade_desktop as u8, value(&self.taskbar.0));
        out += &format!("blur={}\ncolour={}\n", self.blur as u8, value(&self.colour));
        out += &format!("episodes={}\nready={}\n", value(&self.episodes), self.ready as u8);
        out += &format!("theme={}\npaint={}\naccent={}\nsize={}\ncalendar={}\nremind={}\n", self.theme, self.paint as u8, value(&self.accent), self.size, value(&self.calendar), self.remind as u8);
        out += &format!("updates={}\nchecked={}\ntold={}\nwelcomed={}\n", self.updates as u8, self.checked, value(&self.told), self.welcomed as u8);
        for (name, s) in library::NAMES.iter().zip(&self.servers).filter(|(_, s)| s.used()) {
            let name = name.to_lowercase();
            out += &format!("{name}={}\n{name}_key={}\n{name}_quality={}\n{name}_folder={}\n", value(&s.address), value(&s.sealed), s.quality, value(&s.folder));
        }
        for i in 0..WIDGETS {
            out += &format!("on{i}={}\n", self.widget_on[i] as u8);
            out += &format!("pos{i}={},{}\n", self.widget_pos[i].0, self.widget_pos[i].1);
        }
        out
    }

    pub fn save(&self) {
        if let Err(e) = replace("config.ini", &self.text()) {
            log(&format!("could not save settings: {e}"));
        }
    }
}

/// Writes to a temporary file first, so a crash cannot leave half a file.
fn replace(name: &str, text: &str) -> std::io::Result<()> {
    let temporary = folder().join(format!("{name}.tmp"));
    fs::write(&temporary, text)?;
    fs::rename(temporary, folder().join(name))
}

/// The same choice as the rest of Windows.
fn uses_fahrenheit() -> bool {
    use windows::Win32::Globalization::*;
    let mut text = [0u16; 4];
    // 0x0D = LOCALE_IMEASURE: "1" means US units.
    unsafe { GetLocaleInfoEx(windows::core::PCWSTR::null(), 0x0D, Some(&mut text)) > 0 && text[0] == b'1' as u16 }
}

pub fn load_notes() -> String {
    fs::read_to_string(folder().join("notes.txt")).unwrap_or_default()
}

pub fn save_notes(text: &str) -> bool {
    match replace("notes.txt", text) {
        Ok(()) => true,
        Err(e) => {
            log(&format!("could not save notes: {e}"));
            false
        }
    }
}

pub fn load_shelf() -> String {
    fs::read_to_string(folder().join("shelf.txt")).unwrap_or_default()
}

pub fn save_shelf(text: &str) {
    if let Err(e) = replace("shelf.txt", text) {
        log(&format!("could not save the shelf: {e}"));
    }
}

/// Ticks or unticks the checkbox on one line of the notes.
pub fn toggle_check(notes: &str, line: usize) -> String {
    notes
        .lines()
        .enumerate()
        .map(|(i, l)| match (i == line, l.strip_prefix("- [ ]"), l.strip_prefix("- [x]")) {
            (true, Some(rest), _) => format!("- [x]{rest}"),
            (true, _, Some(rest)) => format!("- [ ]{rest}"),
            _ => l.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn log(message: &str) {
    use std::io::Write;
    let path = folder().join("log.txt");
    // Start again rather than grow without limit.
    if fs::metadata(&path).is_ok_and(|m| m.len() > 100_000) {
        let _ = fs::remove_file(&path);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{message}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_stay_on_their_own_lines() {
        let parse = |s: &str| super::Config::from_text(1920, 1.0, Some(s));
        let mut c = parse("wallpaper=1\nradarr=http://nas:7878\nsonarr=http://nas:8989\nengine=C:\\a=b\\project.json\n");
        c.video = "a\nwallpaper=4\nvideo=x.mp4".into();
        c.town = "a\r\nlocked=1".into();
        c.servers[1].folder = "/shows\nradarr=http://other".into();
        let saved = parse(&c.text());
        assert_eq!(saved.wallpaper, 1);
        assert!(!saved.locked && saved.video.is_empty() && saved.town.is_empty());
        assert_eq!(saved.servers[0].address, "http://nas:7878");
        assert_eq!(saved.engine, r"C:\a=b\project.json");
    }

    #[test]
    fn checkbox_toggles_only_its_own_line() {
        let notes = "- [ ] milk\n- [x] eggs\nplain";
        assert_eq!(super::toggle_check(notes, 0), "- [x] milk\n- [x] eggs\nplain");
        assert_eq!(super::toggle_check(notes, 1), "- [ ] milk\n- [ ] eggs\nplain");
        assert_eq!(super::toggle_check(notes, 2), notes);
    }
}
