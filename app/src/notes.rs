//! The notes editor: a dark window that saves as you type.
use crate::config;
use std::cell::Cell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

const SAVE: usize = 1;
const PAPER: COLORREF = COLORREF(0x001c1818);

thread_local! {
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    static BRUSH: Cell<isize> = const { Cell::new(0) };
    static FONT: Cell<isize> = const { Cell::new(0) };
}

fn window() -> Option<HWND> {
    let h = HWND(WINDOW.get() as _);
    (!h.is_invalid() && unsafe { IsWindow(Some(h)).as_bool() }).then_some(h)
}

pub fn is_open() -> bool {
    window().is_some()
}

pub fn register() {
    unsafe {
        let brush = CreateSolidBrush(PAPER);
        BRUSH.set(brush.0 as isize);
        let font = CreateFontW(-18, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        FONT.set(font.0 as isize);
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: brush,
            lpszClassName: w!("SynoramaNotes"),
            ..Default::default()
        };
        RegisterClassW(&class);
    }
}

pub fn open() {
    unsafe {
        if let Some(h) = window() {
            let _ = SetForegroundWindow(h);
            return;
        }
        let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("SynoramaNotes"),
            w!("Notes  ·  start a line with - [ ] for a checkbox"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            460,
            380,
            None,
            None,
            None,
            None,
        ) else {
            return;
        };
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), 4);
        let mut r = RECT::default();
        let _ = GetClientRect(window, &mut r);
        let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32);
        let text = HSTRING::from(config::load_notes().replace("\r\n", "\n").replace('\n', "\r\n"));
        if let Ok(edit) = CreateWindowExW(Default::default(), w!("EDIT"), &text, style, 12, 10, r.right - 24, r.bottom - 20, Some(window), None, None, None) {
            SendMessageW(edit, WM_SETFONT, Some(WPARAM(FONT.get() as usize)), Some(LPARAM(1)));
            let _ = SetFocus(Some(edit));
        }
        WINDOW.set(window.0 as isize);
        let _ = SetForegroundWindow(window);
    }
}

/// Saves whatever is in the open editor.
pub fn flush() {
    let Some(h) = window() else { return };
    unsafe {
        let Ok(edit) = GetWindow(h, GW_CHILD) else { return };
        let mut buffer = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
        let n = GetWindowTextW(edit, &mut buffer) as usize;
        let ok = config::save_notes(&String::from_utf16_lossy(&buffer[..n]).replace("\r\n", "\n"));
        if !ok {
            let _ = SetWindowTextW(h, w!("Notes  ·  COULD NOT SAVE - copy your text somewhere safe"));
        }
        if let Ok(main) = FindWindowW(w!("SynoramaMain"), None) {
            let _ = PostMessageW(Some(main), crate::WM_NOTES_SAVED, WPARAM(0), LPARAM(0));
        }
    }
}

extern "system" fn procedure(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CTLCOLOREDIT => {
                let dc = HDC(wparam.0 as _);
                SetTextColor(dc, COLORREF(0x00f2f2f2));
                SetBkColor(dc, PAPER);
                return LRESULT(BRUSH.get());
            }
            // 0x300 = EN_CHANGE: save shortly after typing pauses.
            WM_COMMAND if (wparam.0 >> 16) & 0xffff == 0x300 => {
                SetTimer(Some(hwnd), SAVE, 600, None);
            }
            WM_TIMER => {
                let _ = KillTimer(Some(hwnd), SAVE);
                flush();
            }
            WM_SIZE => {
                if let Ok(edit) = GetWindow(hwnd, GW_CHILD) {
                    let (w, h) = ((lparam.0 & 0xffff) as i32, ((lparam.0 >> 16) & 0xffff) as i32);
                    let _ = MoveWindow(edit, 12, 10, w - 24, h - 20, true);
                }
            }
            WM_SETFOCUS => {
                if let Ok(edit) = GetWindow(hwnd, GW_CHILD) {
                    let _ = SetFocus(Some(edit));
                }
            }
            WM_CLOSE => {
                flush();
                WINDOW.set(0);
                let _ = DestroyWindow(hwnd);
            }
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
    LRESULT(0)
}
