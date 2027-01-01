//! The small window that asks for a town.
use std::cell::Cell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

const PAPER: COLORREF = COLORREF(0x001c1818);
const FIELD: COLORREF = COLORREF(0x00302a2a);

thread_local! {
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    static PAPERS: Cell<(isize, isize, isize)> = const { Cell::new((0, 0, 0)) };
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
        let (paper, field) = (CreateSolidBrush(PAPER), CreateSolidBrush(FIELD));
        PAPERS.set((paper.0 as isize, field.0 as isize, font.0 as isize));
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: paper,
            lpszClassName: w!("SynoramaTown"),
            ..Default::default()
        };
        RegisterClassW(&class);
    }
}

pub fn open(current: &str) {
    unsafe {
        if let Some(h) = window() {
            let _ = SetForegroundWindow(h);
            return;
        }
        let (w, h) = (420, 170);
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - w) / 2, GetSystemMetrics(SM_CYSCREEN) / 3);
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE;
        let Ok(window) = CreateWindowExW(WS_EX_TOPMOST, w!("SynoramaTown"), w!("Synorama weather"), style, x, y, w, h, None, None, None, None) else { return };
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), 4);
        let font = (Some(WPARAM(PAPERS.get().2 as usize)), Some(LPARAM(1)));
        let text = w!("Type your town, then press Enter. For example: Paris, Texas\nLeave it empty to turn the weather off.");
        if let Ok(label) = CreateWindowExW(Default::default(), w!("STATIC"), text, WS_CHILD | WS_VISIBLE, 16, 52, 380, 70, Some(window), None, None, None) {
            SendMessageW(label, WM_SETFONT, font.0, font.1);
        }
        let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        if let Ok(edit) = CreateWindowExW(Default::default(), w!("EDIT"), &HSTRING::from(current), style, 16, 14, 380, 26, Some(window), Some(HMENU(10 as _)), None, None) {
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
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                let dc = HDC(wparam.0 as _);
                let edit = msg == WM_CTLCOLOREDIT;
                SetTextColor(dc, COLORREF(if edit { 0x00ffffff } else { 0x00b0b0b0 }));
                SetBkColor(dc, if edit { FIELD } else { PAPER });
                return LRESULT(if edit { PAPERS.get().1 } else { PAPERS.get().0 });
            }
            // 1 = Enter, 2 = Escape
            WM_COMMAND if wparam.0 & 0xffff == 1 => {
                let mut buffer = [0u16; 120];
                let n = GetDlgItemTextW(hwnd, 10, &mut buffer) as usize;
                let _ = DestroyWindow(hwnd);
                crate::town_typed(&String::from_utf16_lossy(&buffer[..n]));
            }
            WM_COMMAND if wparam.0 & 0xffff == 2 => {
                let _ = DestroyWindow(hwnd);
            }
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
    LRESULT(0)
}
