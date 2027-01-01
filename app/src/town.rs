//! The small window that asks for one line: a town, or a calendar link.
use crate::paper;
use std::cell::Cell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
pub enum What {
    Town,
    Calendar,
}

thread_local! {
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    static FONT: Cell<isize> = const { Cell::new(0) };
    static ASKING: Cell<What> = const { Cell::new(What::Town) };
}

fn window() -> Option<HWND> {
    let h = HWND(WINDOW.get() as _);
    (!h.is_invalid() && unsafe { IsWindow(Some(h)).as_bool() }).then_some(h)
}

/// Lets Enter and Escape work. True if the message has been dealt with.
pub fn handles(message: &MSG) -> bool {
    window().is_some_and(|h| unsafe { IsDialogMessageW(h, message).as_bool() })
}

pub fn register() {
    unsafe {
        let font = CreateFontW(-17, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        FONT.set(font.0 as isize);
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("SynoramaTown"),
            ..Default::default()
        };
        RegisterClassW(&class);
    }
}

pub fn open(what: What, current: &str) {
    unsafe {
        if let Some(h) = window() {
            if ASKING.get() == what {
                let _ = SetForegroundWindow(h);
                return;
            }
            let _ = DestroyWindow(h);
        }
        ASKING.set(what);
        let town = what == What::Town;
        let (w, h) = if town { (420, 170) } else { (560, 300) };
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - w) / 2, GetSystemMetrics(SM_CYSCREEN) / 3);
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE;
        let Ok(window) = CreateWindowExW(WS_EX_TOPMOST, w!("SynoramaTown"), if town { w!("Synorama weather") } else { w!("Synorama calendar") }, style, x, y, w, h, None, None, None, None) else { return };
        paper::title_bar(window);
        let font = (Some(WPARAM(FONT.get() as usize)), Some(LPARAM(1)));
        let text = if town {
            w!("Type your town, then press Enter. For example: Paris, Texas\nLeave it empty to turn the weather off.")
        } else {
            w!("Paste your calendar's private .ics link, then press Enter.\n\nGoogle: Settings, your calendar, \"Secret address in iCal format\"\nOutlook: Settings, Shared calendars, Publish, the ICS link\niCloud: share the calendar as a Public Calendar\n\nThe link is stored encrypted and only sent to the server it belongs to.\nAn empty line turns the calendar off.")
        };
        if let Ok(label) = CreateWindowExW(Default::default(), w!("STATIC"), text, WS_CHILD | WS_VISIBLE, 16, 52, w - 40, h - 100, Some(window), None, None, None) {
            SendMessageW(label, WM_SETFONT, font.0, font.1);
        }
        let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        if let Ok(edit) = CreateWindowExW(Default::default(), w!("EDIT"), &HSTRING::from(current), style, 16, 14, w - 40, 26, Some(window), Some(HMENU(10 as _)), None, None) {
            SendMessageW(edit, WM_SETFONT, font.0, font.1);
            // 0xB1 = EM_SETSEL: select what is there, so typing replaces it.
            SendMessageW(edit, 0xB1, Some(WPARAM(0)), Some(LPARAM(-1)));
            let _ = SetFocus(Some(edit));
        }
        WINDOW.set(window.0 as isize);
        let _ = SetForegroundWindow(window);
    }
}

extern "system" fn procedure(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return paper::erase(hwnd, wparam),
            WM_CTLCOLOREDIT => return paper::control(wparam, true, false),
            WM_CTLCOLORSTATIC => return paper::control(wparam, false, true),
            // 1 = Enter, 2 = Escape
            WM_COMMAND if wparam.0 & 0xffff == 1 => {
                let mut buffer = [0u16; 2100];
                let n = GetDlgItemTextW(hwnd, 10, &mut buffer) as usize;
                let text = String::from_utf16_lossy(&buffer[..n]);
                if ASKING.get() == What::Town {
                    let _ = DestroyWindow(hwnd);
                    crate::town_typed(&text);
                } else if let Err(why) = crate::calendar_typed(text.trim()) {
                    MessageBoxW(Some(hwnd), &HSTRING::from(why), w!("Synorama"), MB_OK | MB_ICONINFORMATION);
                } else {
                    let _ = DestroyWindow(hwnd);
                }
            }
            WM_COMMAND if wparam.0 & 0xffff == 2 => {
                let _ = DestroyWindow(hwnd);
            }
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
    LRESULT(0)
}
