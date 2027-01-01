//! Taskbar settings. All but one are Windows' own switches. The see-through background needs a
//! small helper inside Explorer (the clear folder), loaded only when that option is turned on.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ADVANCED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
const SEARCH: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Search");
const DEVELOPER: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced\\TaskbarDeveloperSettings");

pub struct Setting {
    pub label: &'static str,
    key: PCWSTR,
    name: &'static str,
    /// What each number means. Empty for a plain switch.
    pub options: &'static [(u32, &'static str)],
    /// What Windows does when nothing is set.
    usual: u32,
}
// The pointers are to constant text.
unsafe impl Sync for Setting {}

#[cfg(test)]
const CHOICES: usize = 5;
pub static SETTINGS: [Setting; 8] = [
    Setting { label: "Position", key: ADVANCED, name: "TaskbarLocation", options: &[(3, "Bottom"), (1, "Top"), (0, "Left"), (2, "Right")], usual: 3 },
    Setting { label: "Alignment", key: ADVANCED, name: "TaskbarAl", options: &[(1, "Center"), (0, "Left")], usual: 1 },
    Setting { label: "Icon size", key: ADVANCED, name: "IconSizePreference", options: &[(1, "Normal"), (2, "Automatic"), (0, "Small")], usual: 2 },
    Setting { label: "Group apps", key: ADVANCED, name: "TaskbarGlomLevel", options: &[(0, "Always"), (1, "When full"), (2, "Never")], usual: 0 },
    Setting { label: "Search", key: SEARCH, name: "SearchboxTaskbarMode", options: &[(2, "Box"), (3, "Button"), (1, "Icon"), (0, "Hidden")], usual: 2 },
    Setting { label: "Seconds in clock", key: ADVANCED, name: "ShowSecondsInSystemClock", options: &[], usual: 0 },
    Setting { label: "Task view button", key: ADVANCED, name: "ShowTaskViewButton", options: &[], usual: 1 },
    Setting { label: "End task in menus", key: DEVELOPER, name: "TaskbarEndTask", options: &[], usual: 0 },
];
/// How solid the taskbar's background stays, out of 100.
pub const FADES: [(&str, u32); 4] = [("Off", 100), ("A little", 60), ("Half", 30), ("Clear", 0)];

fn read(key: PCWSTR, name: &str) -> Option<u32> {
    let (mut value, mut size) = (0u32, 4u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key, &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some((&mut value as *mut u32).cast()), Some(&mut size)).is_ok() }.then_some(value)
}

pub fn get(i: usize) -> u32 {
    read(SETTINGS[i].key, SETTINGS[i].name).unwrap_or(SETTINGS[i].usual)
}

pub fn at_side() -> bool {
    matches!(get(0), 0 | 2)
}

pub fn option_name(i: usize) -> &'static str {
    let now = get(i);
    SETTINGS[i].options.iter().find(|o| o.0 == now).map_or("Custom", |o| o.1)
}

/// Moving the taskbar came with Windows 11 26H2.
pub fn can_move() -> bool {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| {
        let (mut text, mut size) = ([0u16; 16], 32u32);
        let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let fine = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, w!("CurrentBuildNumber"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size)).is_ok() };
        if fine { String::from_utf16_lossy(&text).trim_matches('\0').parse().unwrap_or(0) } else { 0 }
    }) >= 26300
}

fn write(i: usize, value: u32) -> bool {
    let s = &SETTINGS[i];
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, s.key, &HSTRING::from(s.name), REG_DWORD.0, Some((&value as *const u32).cast()), 4).is_ok() }
}

/// Explorer reads its settings again when told that they changed.
fn tell() {
    unsafe {
        let _ = SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("TraySettings").0 as isize));
    }
}

/// What things were before Notch first touched them: "TaskbarAl=-;hide=0". "-" means not set.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Before(pub String);

impl Before {
    fn remember(&mut self, name: &str, value: Option<u32>) {
        if self.find(name).is_none() {
            if !self.0.is_empty() {
                self.0.push(';');
            }
            self.0 += &format!("{name}={}", value.map_or("-".into(), |v| v.to_string()));
        }
    }

    /// Nothing if it was never touched; otherwise the number, if there was one.
    fn find(&self, name: &str) -> Option<Option<u32>> {
        self.0.split(';').filter_map(|p| p.split_once('=')).find(|p| p.0 == name).map(|p| p.1.parse().ok())
    }
}

/// Changes a setting. False if Windows did not allow it.
pub fn set(i: usize, value: u32, before: &mut Before) -> bool {
    before.remember(SETTINGS[i].name, read(SETTINGS[i].key, SETTINGS[i].name));
    let done = write(i, value);
    tell();
    done
}

fn bar() -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: unsafe { FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default() }, ..Default::default() }
}

pub fn hides() -> bool {
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut bar()) as u32 & ABS_AUTOHIDE != 0 }
}

pub fn set_hide(on: bool, before: &mut Before) {
    before.remember("hide", Some(hides() as u32));
    hide(on);
}

fn hide(on: bool) {
    let mut data = bar();
    data.lParam = LPARAM(if on { ABS_AUTOHIDE } else { 0 } as isize);
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut data) };
}

include!("../clear/src/shared.rs");

/// The part that Explorer loads. It is unpacked only when the option is turned on.
const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/clear/release/notch_clear.dll"));

struct Link {
    state: &'static State,
    changed: isize,
}

/// Sets how solid the background is, leaving the icons alone. Does nothing if it is right already.
/// Returns false if the helper could not be started.
pub fn background(level: usize, covered: bool) -> bool {
    static LINK: OnceLock<Option<Link>> = OnceLock::new();
    static STARTED: AtomicBool = AtomicBool::new(false);
    let solid = if covered { 100 } else { FADES[level.min(FADES.len() - 1)].1 };
    if solid == 100 && LINK.get().is_none() {
        return true;
    }
    let link = LINK.get_or_init(|| unsafe {
        let state = open_state()?;
        // Held until Notch ends, which is how the helper notices. It may be letting go of the last one.
        let alive = CreateMutexW(None, true, ALIVE).ok()?;
        WaitForSingleObject(alive, 1000);
        state.solid.store(100, Relaxed);
        Some(Link { state, changed: CreateEventW(None, false, false, CHANGED).ok()?.0 as isize })
    });
    let Some(link) = link else { return false };
    if link.state.solid.swap(solid, Relaxed) != solid || !STARTED.load(Relaxed) {
        unsafe {
            let _ = SetEvent(HANDLE(link.changed as _));
        }
    }
    if STARTED.swap(true, Relaxed) {
        return true;
    }
    let ready = unsafe { OpenEventW(SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000), false, READY).map(|e| CloseHandle(e)).is_ok() };
    // A process of its own, because it has to load a large part of Windows for a moment.
    ready || std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg("--clear-taskbar").spawn()).is_ok()
}

/// What the helper reports: pieces found, and its last error.
pub fn background_report() -> (u32, u32) {
    open_state().map_or((0, 0), |s| (s.found.load(Relaxed), s.error.load(Relaxed)))
}

/// Writes the helper to disk. Explorer keeps an old one open until the next sign-in, so each
/// version has its own name.
fn unpack() -> std::io::Result<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut hash = std::hash::DefaultHasher::new();
    HELPER.hash(&mut hash);
    let folder = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Notch");
    std::fs::create_dir_all(&folder)?;
    let file = folder.join(format!("taskbar-{:016x}.dll", hash.finish()));
    for old in std::fs::read_dir(&folder)?.flatten().map(|e| e.path()) {
        if old != file && old.file_name().is_some_and(|n| n.to_string_lossy().starts_with("taskbar-")) {
            let _ = std::fs::remove_file(old);
        }
    }
    if std::fs::read(&file).ok().as_deref() != Some(HELPER) {
        std::fs::write(&file, HELPER)?;
    }
    Ok(file)
}

/// Asks Windows to load the helper into Explorer, through the interface made for developer tools.
pub fn load_helper() -> Result<()> {
    type Start = unsafe extern "system" fn(PCWSTR, u32, PCWSTR, PCWSTR, GUID, PCWSTR) -> HRESULT;
    let file = unpack().map_err(|e| Error::new(E_FAIL, e.to_string()))?;
    unsafe {
        let xaml = LoadLibraryExW(w!("Windows.UI.Xaml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let start = GetProcAddress(xaml, s!("InitializeXamlDiagnosticsEx")).ok_or_else(Error::from_win32)?;
        let start: Start = std::mem::transmute(start);
        // Each connection has a number, and some may be taken.
        let file = HSTRING::from(file.as_path());
        let mut result = E_FAIL;
        // At sign-in the taskbar may still be on its way.
        for wait in 0..30 {
            if wait > 0 {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            let mut explorer = 0;
            let Ok(bar) = FindWindowW(w!("Shell_TrayWnd"), None) else { continue };
            GetWindowThreadProcessId(bar, Some(&mut explorer));
            for n in 1..=100 {
                let name = HSTRING::from(format!("VisualDiagConnection{n}"));
                result = start(PCWSTR(name.as_ptr()), explorer, PCWSTR::null(), PCWSTR(file.as_ptr()), CLASS, PCWSTR::null());
                if result != HRESULT::from_win32(ERROR_NOT_FOUND.0) {
                    break;
                }
            }
            if result.is_ok() {
                break;
            }
        }
        result.ok()
    }
}

/// Puts back everything Notch changed. Written out in full, because Explorer does not always
/// notice when a setting disappears.
pub fn restore(before: &mut Before) {
    for (i, s) in SETTINGS.iter().enumerate() {
        if let Some(old) = before.find(s.name) {
            write(i, old.unwrap_or(s.usual));
        }
    }
    if let Some(old) = before.find("hide") {
        hide(old == Some(1));
    }
    tell();
    before.0.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_value_is_the_one_kept() {
        let mut b = Before::default();
        b.remember("TaskbarAl", None);
        b.remember("TaskbarAl", Some(0));
        b.remember("hide", Some(1));
        assert_eq!(b.0, "TaskbarAl=-;hide=1");
        assert_eq!((b.find("TaskbarAl"), b.find("hide"), b.find("other")), (Some(None), Some(Some(1)), None));
    }

    #[test]
    fn usual_values_have_a_name() {
        for s in SETTINGS.iter().take(CHOICES) {
            assert!(s.options.iter().any(|o| o.0 == s.usual), "{}", s.label);
        }
        assert!(SETTINGS[CHOICES..].iter().all(|s| s.options.is_empty() && s.usual < 2));
    }
}
