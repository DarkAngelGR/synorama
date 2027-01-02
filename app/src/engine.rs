//! Wallpaper Engine: finds it, lists its wallpapers, and tells it what to show using its own
//! documented commands. Video wallpapers are played by Synorama, without Wallpaper Engine running.
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::*;
use windows::Data::Json::JsonObject;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted to the settings window when there is more to show.
pub const WM_ENGINE: u32 = WM_APP + 20;
const NUMBER: &str = "431960";
const PROGRAMS: [&str; 2] = ["wallpaper64.exe", "wallpaper32.exe"];

#[derive(Clone, PartialEq, Debug)]
pub struct Project {
    pub title: String,
    /// Synorama can play this by itself.
    pub video: bool,
    /// The video, or the project.json for Wallpaper Engine.
    pub path: PathBuf,
    preview: PathBuf,
}

fn text_value(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let (mut text, mut size) = ([0u16; 512], 1024u32);
    unsafe { RegGetValueW(root, key, name, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size)).ok().ok()? };
    Some(String::from_utf16_lossy(&text[..text.iter().position(|c| *c == 0)?]))
}

/// Every folder Steam keeps games in.
fn libraries() -> Vec<PathBuf> {
    let steam = text_value(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath")).or_else(|| text_value(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\WOW6432Node\\Valve\\Steam"), w!("InstallPath")));
    let Some(steam) = steam.map(|s| PathBuf::from(s.replace('/', "\\"))) else { return Vec::new() };
    let list = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")).unwrap_or_default();
    let mut all = vec![steam];
    for path in read_libraries(&list) {
        // Steam writes its own folder in the list too, with other slashes and capitals.
        if !all.iter().any(|a| a.canonicalize().ok().is_some_and(|a| Some(a) == path.canonicalize().ok())) {
            all.push(path);
        }
    }
    all
}

fn read_libraries(list: &str) -> Vec<PathBuf> {
    list.lines()
        .filter_map(|l| l.trim().strip_prefix("\"path\"")?.trim().strip_prefix('"')?.strip_suffix('"'))
        .map(|p| PathBuf::from(p.replace("\\\\", "\\")))
        .collect()
}

fn home(libraries: &[PathBuf]) -> Option<PathBuf> {
    libraries.iter().map(|l| l.join("steamapps").join("common").join("wallpaper_engine")).find(|f| program(f).is_some() || f.join("launcher.exe").is_file())
}

/// Its programs are put in place the first time it is opened from Steam.
fn program(home: &Path) -> Option<&'static str> {
    PROGRAMS.into_iter().find(|p| home.join(p).is_file())
}

pub fn ready() -> bool {
    home(&libraries()).is_some_and(|h| program(&h).is_some())
}

/// Opens its own window, through Steam.
pub fn open() {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    unsafe { ShellExecuteW(None, w!("open"), w!("steam://rungameid/431960"), None, None, SW_SHOWNORMAL) };
}

/// Which of its two programs is running, if any.
fn running() -> Option<&'static str> {
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let (mut more, mut found) = (Process32FirstW(all, &mut entry).is_ok(), None);
        while more && found.is_none() {
            let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase();
            found = PROGRAMS.into_iter().find(|p| *p == name);
            more = Process32NextW(all, &mut entry).is_ok();
        }
        let _ = CloseHandle(all);
        found
    }
}

/// A file inside the project's own folder; anything pointing elsewhere is refused.
fn within(folder: &Path, name: &str) -> Option<PathBuf> {
    let inner = Path::new(name);
    (!name.is_empty() && !name.contains(char::is_control) && inner.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))).then(|| folder.join(inner))
}

fn read_project(folder: &Path, text: &str) -> Option<Project> {
    let o = JsonObject::Parse(&HSTRING::from(text.trim_start_matches('\u{feff}'))).ok()?;
    let get = |name: &str| o.GetNamedString(&HSTRING::from(name)).map(|s| s.to_string()).unwrap_or_default();
    let (kind, file) = (get("type").to_lowercase(), within(folder, &get("file")));
    let playable = file.as_ref().and_then(|f| f.extension()).is_some_and(|e| ["mp4", "mov", "wmv", "m4v", "avi", "mkv", "webm"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    let video = kind == "video" && playable;
    // Variations of another wallpaper have no file of their own, only the number of the original.
    if file.is_none() && get("dependency").is_empty() {
        return None;
    }
    let title = Some(get("title").trim().to_string()).filter(|t| !t.is_empty()).unwrap_or("Untitled".into());
    Some(Project { title, video, path: if video { file? } else { folder.join("project.json") }, preview: within(folder, &get("preview")).unwrap_or_default() })
}

fn projects(libraries: &[PathBuf], home: &Path) -> Vec<Project> {
    let mut folders: Vec<PathBuf> = libraries.iter().map(|l| l.join("steamapps").join("workshop").join("content").join(NUMBER)).collect();
    folders.extend(["myprojects", "defaultprojects"].map(|p| home.join("projects").join(p)));
    let mut all: Vec<Project> = folders
        .iter()
        .filter_map(|f| std::fs::read_dir(f).ok())
        .flat_map(|entries| entries.flatten())
        .filter_map(|e| read_project(&e.path(), &std::fs::read_to_string(e.path().join("project.json")).ok()?))
        .collect();
    all.sort_by_key(|p| p.title.to_lowercase());
    all
}

/// One after another, so a quick change of mind ends with the last choice.
static TURN: Mutex<()> = Mutex::new(());

/// Runs commands in order, in the background. Starts Wallpaper Engine first if asked to.
fn control(start: bool, commands: Vec<Vec<String>>) {
    std::thread::spawn(move || {
        let _turn = TURN.lock();
        let Some(home) = home(&libraries()) else { return };
        let run = |program: &str, args: &[String]| {
            let done = std::process::Command::new(home.join(program)).args(args).current_dir(&home).spawn();
            if let Err(e) = done {
                crate::config::log(&format!("could not reach Wallpaper Engine: {e}"));
            }
        };
        let program = match running() {
            Some(p) => p,
            None if start => {
                let Some(p) = program(&home) else { return };
                run(p, &[]);
                for _ in 0..20 {
                    std::thread::sleep(Duration::from_millis(500));
                    if running().is_some() {
                        break;
                    }
                }
                // It takes commands only once it has settled.
                std::thread::sleep(Duration::from_secs(3));
                p
            }
            None => return,
        };
        for c in &commands {
            let args: Vec<String> = ["-control".to_string()].into_iter().chain(c.iter().cloned()).collect();
            run(program, &args);
            std::thread::sleep(Duration::from_millis(400));
        }
    });
}

pub fn show(project: &str) {
    control(true, vec![vec!["play".into()], vec!["openWallpaper".into(), "-file".into(), project.into()]]);
}

/// Another wallpaper took over. It keeps running, but draws nothing.
pub fn close() {
    control(false, vec![vec!["closeWallpaper".into()]]);
}

/// Whether its own settings still name this project. It may have been closed by Synorama since.
fn remembers(settings: &str, project: &str) -> bool {
    let Some(folder) = Path::new(project).parent().filter(|f| !f.as_os_str().is_empty()) else { return false };
    let plain = |t: &str| t.to_lowercase().replace("\\\\", "/").replace('\\', "/");
    let chosen = settings.split_once("\"selectedwallpapers\"").map_or("", |s| s.1);
    plain(chosen).contains(&(plain(&folder.to_string_lossy()) + "/"))
}

/// At sign-in it shows its last wallpaper again, even one that Synorama has replaced since.
/// One picked in its own window is left alone.
pub fn close_later(project: String) {
    std::thread::spawn(move || {
        for _ in 0..18 {
            std::thread::sleep(Duration::from_secs(5));
            if running().is_some() {
                std::thread::sleep(Duration::from_secs(5));
                let settings = home(&libraries()).and_then(|h| std::fs::read_to_string(h.join("config.json")).ok()).unwrap_or_default();
                if remembers(&settings, &project) {
                    close();
                }
                return;
            }
        }
    });
}

pub fn pause(on: bool) {
    control(false, vec![vec![if on { "pause" } else { "play" }.into()]]);
}

/// After signing in, Wallpaper Engine usually starts by itself. Help only if it has not.
pub fn start_later() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(25));
        if running().is_none() {
            control(true, Vec::new());
        }
    });
}

// ---------- the list in the settings window ----------

#[derive(Default)]
struct News {
    found: Option<Option<Vec<Project>>>,
    pictures: Vec<(usize, Option<Vec<u8>>)>,
}

pub struct Browser {
    /// Nothing while still looking.
    pub projects: Option<Vec<Project>>,
    pub missing: bool,
    /// It has been opened once, so it can be told what to show.
    pub ready: bool,
    pub pictures: HashMap<usize, IWICBitmapSource>,
    pub scroll: usize,
    size: (u32, u32),
    asked: HashSet<usize>,
    asks: Sender<usize>,
    news: Arc<Mutex<News>>,
}

impl Browser {
    /// `size` is the size of a picture in pixels. The work ends when the browser is dropped.
    pub fn open(window: HWND, size: (u32, u32)) -> Browser {
        let (asks, inbox) = channel::<usize>();
        let news: Arc<Mutex<News>> = Default::default();
        let (out, window) = (news.clone(), window.0 as isize);
        std::thread::spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
            let tell = || {
                let _ = PostMessageW(Some(HWND(window as _)), WM_ENGINE, WPARAM(0), LPARAM(0));
            };
            let libraries = libraries();
            let found = home(&libraries).map(|h| projects(&libraries, &h));
            if let Ok(mut n) = out.lock() {
                n.found = Some(found.clone());
            }
            tell();
            if let (Some(found), Ok(wic)) = (found, CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)) {
                while let Ok(i) = inbox.recv() {
                    let picture = found.get(i).and_then(|p| preview(&wic, &p.preview, size).ok());
                    if let Ok(mut n) = out.lock() {
                        n.pictures.push((i, picture));
                    }
                    tell();
                }
            }
            CoUninitialize();
        });
        Browser { projects: None, missing: false, ready: true, pictures: HashMap::new(), scroll: 0, size, asked: HashSet::new(), asks, news }
    }

    pub fn collect(&mut self, f: &crate::draw::Factories) {
        let new = self.news.lock().map(|mut n| std::mem::take(&mut *n)).unwrap_or_default();
        if let Some(found) = new.found {
            (self.missing, self.ready) = (found.is_none(), ready());
            self.projects = Some(found.unwrap_or_default());
        }
        for (i, pixels) in new.pictures {
            let made = pixels.and_then(|p| unsafe { f.wic.CreateBitmapFromMemory(self.size.0, self.size.1, &GUID_WICPixelFormat32bppPBGRA, self.size.0 * 4, &p) }.ok()?.cast().ok());
            if let Some(made) = made {
                self.pictures.insert(i, made);
            }
        }
    }

    /// Pictures are loaded only for what is on screen.
    pub fn want(&mut self, range: std::ops::Range<usize>) {
        for i in range {
            if self.asked.insert(i) {
                let _ = self.asks.send(i);
            }
        }
    }

    /// Made-up contents for --snapshot and tests.
    pub fn sample(count: usize) -> Browser {
        let names = ["Rainy Window", "Neon City", "Koi Pond", "Retro Sunset Drive", "Forest Train", "Lo-fi Room", "Deep Space"];
        let projects = (0..count).map(|i| Project { title: names[i % names.len()].into(), video: i % 2 == 0, path: format!("p{i}").into(), preview: PathBuf::new() }).collect();
        Browser { projects: Some(projects), missing: false, ready: true, pictures: HashMap::new(), scroll: 0, size: (98, 74), asked: HashSet::new(), asks: channel().0, news: Default::default() }
    }
}

/// The middle of the first frame of a preview, in the shape asked for.
fn preview(wic: &IWICImagingFactory, path: &Path, size: (u32, u32)) -> Result<Vec<u8>> {
    unsafe {
        let frame = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let (w, h) = crate::draw::reasonable(&frame)?;
        let (cut_w, cut_h) = (w.min(h * size.0 / size.1).max(1), h.min(w * size.1 / size.0).max(1));
        let clipper = wic.CreateBitmapClipper()?;
        clipper.Initialize(&frame, &WICRect { X: ((w - cut_w) / 2) as i32, Y: ((h - cut_h) / 2) as i32, Width: cut_w as i32, Height: cut_h as i32 })?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(&clipper, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&converter, size.0, size.1, WICBitmapInterpolationModeFant)?;
        let mut pixels = vec![0u8; (size.0 * size.1 * 4) as usize];
        scaler.CopyPixels(std::ptr::null(), size.0 * 4, &mut pixels)?;
        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_libraries_are_read() {
        let list = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Games\"\n\t}\n}";
        assert_eq!(read_libraries(list), [PathBuf::from("C:\\Program Files (x86)\\Steam"), PathBuf::from("D:\\Games")]);
        assert!(read_libraries("").is_empty());
    }

    #[test]
    fn projects_are_sorted_into_ours_and_theirs() {
        let f = Path::new("C:\\w\\1");
        let p = |t: &str| read_project(f, t);
        let v = p("\u{feff}{\"title\":\"Rain\",\"type\":\"Video\",\"file\":\"rain.mp4\",\"preview\":\"preview.gif\"}").unwrap();
        assert!(v.video && v.path == f.join("rain.mp4") && v.preview == f.join("preview.gif"));
        let s = p(r#"{"title":" ","type":"scene","file":"scene.json"}"#).unwrap();
        assert!(!s.video && s.path == f.join("project.json") && s.title == "Untitled");
        // A variation, an unplayable video, and things that are not wallpapers.
        assert!(p(r#"{"title":"Mine","dependency":"123","preset":{}}"#).is_some());
        assert!(!p(r#"{"type":"video","file":"a.ogv"}"#).unwrap().video);
        assert_eq!(p("{}"), None);
        assert_eq!(p("nonsense"), None);
        assert_eq!(p(r#"{"type":"video","file":"..\\..\\secret.mp4"}"#), None);
        assert_eq!(p(r#"{"type":"video","file":"C:\\secret.mp4"}"#), None);
        assert_eq!(p(r#"{"type":"video","file":"a\nwallpaper=4\nvideo=other.mp4"}"#), None);
        assert_eq!(p(r#"{"type":"video","file":"\\\\host\\share\\other.mp4"}"#), None);
        assert_eq!(p(r#"{"type":"video","file":"\\\\?\\C:\\other.mp4"}"#), None);
    }

    #[test]
    fn only_our_own_choice_is_closed_again() {
        let settings = r#"{"recent":"c:/w/old/scene.json","selectedwallpapers":{"Monitor0":{"file":"C:/w/deep/scene.json"}}}"#;
        assert!(remembers(settings, "c:\\w\\deep\\project.json"));
        assert!(!remembers(settings, "c:\\w\\old\\project.json"));
        assert!(!remembers(settings, "c:\\w\\de\\project.json"));
        assert!(!remembers(settings, ""));
        assert!(!remembers("", "c:\\w\\deep\\project.json"));
    }

    /// Reads the real Steam folders and changes nothing.
    #[test]
    #[ignore]
    fn live_projects() {
        let found = libraries();
        let home = home(&found).expect("not installed");
        println!("{} ready={}", home.display(), program(&home).is_some());
        let all = projects(&found, &home);
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).unwrap() };
        let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap() };
        for p in &all {
            println!("{} video={} {} preview={:?}", p.title, p.video, p.path.display(), preview(&wic, &p.preview, (98, 74)).map(|p| p.len()).ok());
        }
    }
}
