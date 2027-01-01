//! Keyboard shortcuts. Windows is asked to report two key combinations; nothing else that is
//! typed is ever seen, and both are handed back while a game is up.
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ISLAND: usize = 0;
pub const CLIPBOARD: usize = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Key {
    /// 1 = Alt, 2 = Ctrl, 4 = Shift, the same numbers Windows uses.
    pub mods: u32,
    pub code: u32,
}

pub const DEFAULTS: [Option<Key>; 2] = [Some(Key { mods: 3, code: b'N' as u32 }), Some(Key { mods: 3, code: b'C' as u32 })];

impl Key {
    /// Ordinary typing and everyday shortcuts such as Ctrl+C must keep working.
    pub fn allowed(&self) -> bool {
        let function = (VK_F1.0 as u32..=VK_F24.0 as u32).contains(&self.code);
        let strong = self.mods & 3 != 0;
        strong && if function { *self != Key { mods: 1, code: VK_F4.0 as u32 } } else { self.mods.count_ones() >= 2 }
    }

    pub fn save(key: Option<Key>) -> String {
        key.map_or("none".into(), |k| format!("{},{}", k.mods, k.code))
    }

    /// Anything unreadable counts as no shortcut.
    pub fn load(text: &str) -> Option<Key> {
        let (mods, code) = text.split_once(',')?;
        let key = Key { mods: mods.parse().ok()?, code: code.parse().ok()? };
        (key.mods < 8 && (1..255).contains(&key.code) && key.allowed()).then_some(key)
    }

    pub fn name(&self) -> String {
        let mut out = String::new();
        for (bit, name) in [(2, "Ctrl + "), (1, "Alt + "), (4, "Shift + ")] {
            if self.mods & bit != 0 {
                out += name;
            }
        }
        match self.code {
            c @ (0x30..=0x39 | 0x41..=0x5a) => out.push(c as u8 as char),
            c if (VK_F1.0 as u32..=VK_F24.0 as u32).contains(&c) => out += &format!("F{}", c - VK_F1.0 as u32 + 1),
            c => unsafe {
                let scan = MapVirtualKeyW(c, MAPVK_VK_TO_VSC_EX);
                let extended = if scan & 0xff00 == 0xe000 { 1 << 24 } else { 0 };
                let mut name = [0u16; 40];
                let n = GetKeyNameTextW(((scan & 0xff) << 16 | extended) as i32, &mut name);
                out += &if n > 0 { String::from_utf16_lossy(&name[..n as usize]) } else { format!("key {c}") };
            },
        }
        out
    }

    pub fn register(&self, hwnd: HWND, id: usize) -> bool {
        unsafe { RegisterHotKey(Some(hwnd), id as i32 + 1, HOT_KEY_MODIFIERS(self.mods) | MOD_NOREPEAT, self.code).is_ok() }
    }
}

pub fn release(hwnd: HWND, id: usize) {
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), id as i32 + 1);
    }
}

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

/// Ctrl, Alt and Shift as they are held now.
pub fn held() -> u32 {
    down(VK_MENU) as u32 | (down(VK_CONTROL) as u32) << 1 | (down(VK_SHIFT) as u32) << 2
}

/// Keys that would change what Ctrl+V means, or would be typed into the other window, are up.
pub fn hands_off() -> bool {
    let digits = (0x31..=0x35).chain(0x61..=0x65).map(VIRTUAL_KEY);
    held() == 0 && ![VK_LWIN, VK_RWIN, VK_RETURN, VK_ESCAPE].into_iter().chain(digits).any(down)
}

/// Presses Ctrl+V once, in whichever window is in front.
pub fn press_paste() -> bool {
    let key = |code: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: code,
                wScan: unsafe { MapVirtualKeyW(code.0 as u32, MAPVK_VK_TO_VSC) } as u16,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                ..Default::default()
            },
        },
    };
    let all = [key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)];
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) == all.len() as u32 }
}

/// The window in front belongs to the same program as this one.
pub fn in_front(h: HWND) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        let (mut a, mut b) = (0, 0);
        GetWindowThreadProcessId(front, Some(&mut a));
        GetWindowThreadProcessId(h, Some(&mut b));
        front == h || (a != 0 && a == b)
    }
}

/// Windows lets a program come to the front when its shortcut was pressed.
pub fn bring_forward(h: HWND) -> bool {
    unsafe { SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyday_keys_cannot_be_taken() {
        let key = |mods, code: u32| Key { mods, code };
        assert!(!key(0, 0x41).allowed()); // A
        assert!(!key(4, 0x41).allowed()); // Shift+A
        assert!(!key(2, 0x43).allowed()); // Ctrl+C
        assert!(!key(1, 0x73).allowed()); // Alt+F4
        assert!(!key(4, 0x74).allowed()); // Shift+F5
        assert!(key(2, 0x74).allowed()); // Ctrl+F5
        assert!(key(3, 0x4e).allowed());
        assert!(key(6, 0x56).allowed());
        assert!(DEFAULTS.iter().flatten().all(Key::allowed));
    }

    #[test]
    fn shortcuts_survive_saving() {
        for key in [None, DEFAULTS[0], Some(Key { mods: 7, code: 0x20 })] {
            assert_eq!(Key::load(&Key::save(key)), key);
        }
        for bad in ["", "3", "3,", "x,78", "0,65", "2,67", "3,999", "-1,78", "9,78"] {
            assert_eq!(Key::load(bad), None, "{bad}");
        }
        assert_eq!(DEFAULTS[0].unwrap().name(), "Ctrl + Alt + N");
        assert_eq!(Key { mods: 6, code: 0x7b }.name(), "Ctrl + Shift + F12");
        assert!(!Key { mods: 3, code: 0x20 }.name().contains("key"));
    }
}
