//! Taskbar settings. Only Windows' own switches are used: nothing is loaded into Explorer.
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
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
/// How solid the taskbar stays, out of 255.
pub const FADES: [(&str, u8); 4] = [("Off", 255), ("A little", 217), ("Half", 166), ("A lot", 110)];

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
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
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

/// Makes the whole bar see-through, icons included. Called now and then, because Explorer may
/// have made a new taskbar. Does nothing if it is already right.
pub fn fade(level: usize) {
    let solid = FADES[level.min(FADES.len() - 1)].1;
    unsafe {
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut after = None;
            while let Ok(h) = FindWindowExW(None, after, class, None) {
                after = Some(h);
                let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
                let layered = style & WS_EX_LAYERED.0 as isize != 0;
                let mut now = 255u8;
                if layered {
                    let _ = GetLayeredWindowAttributes(h, None, Some(&mut now), None);
                }
                if now == solid {
                    continue;
                }
                if !layered {
                    SetWindowLongPtrW(h, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
                }
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), solid, LWA_ALPHA);
                if solid == 255 {
                    SetWindowLongPtrW(h, GWL_EXSTYLE, style & !(WS_EX_LAYERED.0 as isize));
                }
            }
        }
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
    fade(0);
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
