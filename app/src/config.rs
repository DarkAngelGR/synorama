//! Settings and notes, stored as plain text in %APPDATA%\Notch.
use std::{fs, path::PathBuf};

pub const WIDGETS: usize = 4;

#[derive(Clone)]
pub struct Config {
    /// 0 = off, 1..=3 = built-in animation, 4 = the user's video
    pub wallpaper: u32,
    pub video: String,
    pub widget_on: [bool; WIDGETS],
    pub widget_pos: [(i32, i32); WIDGETS],
}

pub fn folder() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default();
    let dir = base.join("Notch");
    let _ = fs::create_dir_all(&dir);
    dir
}

impl Config {
    pub fn load(screen_w: i32) -> Config {
        let x = screen_w - 300;
        let mut c = Config {
            wallpaper: 1,
            video: String::new(),
            // Now playing starts off: the island already shows the song.
            widget_on: [true, false, true, true],
            widget_pos: [(x, 56), (x, 376), (x, 376), (x, 530)],
        };
        let text = fs::read_to_string(folder().join("config.ini")).unwrap_or_default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            match key {
                "wallpaper" => c.wallpaper = value.parse().unwrap_or(1),
                "video" => c.video = value.to_string(),
                _ => {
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

    pub fn save(&self) {
        let mut out = format!("wallpaper={}\nvideo={}\n", self.wallpaper, self.video);
        for i in 0..WIDGETS {
            out += &format!("on{i}={}\n", self.widget_on[i] as u8);
            out += &format!("pos{i}={},{}\n", self.widget_pos[i].0, self.widget_pos[i].1);
        }
        let _ = fs::write(folder().join("config.ini"), out);
    }
}

pub fn load_notes() -> String {
    fs::read_to_string(folder().join("notes.txt")).unwrap_or_default()
}

pub fn save_notes(text: &str) {
    let _ = fs::write(folder().join("notes.txt"), text);
}

pub fn log(message: &str) {
    use std::io::Write;
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(folder().join("log.txt")) {
        let _ = writeln!(f, "{message}");
    }
}
