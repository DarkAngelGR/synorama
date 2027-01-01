//! The small window that asks for a server's address and key.
use crate::library::NAMES;
use std::cell::Cell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

const PAPER: COLORREF = COLORREF(0x001c1818);
const FIELD: COLORREF = COLORREF(0x00302a2a);
const ADDRESS: i32 = 10;
const KEY: i32 = 11;

thread_local! {
    static WINDOW: Cell<(isize, usize)> = const { Cell::new((0, 0)) };
    static PAPERS: Cell<(isize, isize, isize)> = const { Cell::new((0, 0, 0)) };
}

fn window() -> Option<HWND> {
    let h = HWND(WINDOW.get().0 as _);
    (!h.is_invalid() && unsafe { IsWindow(Some(h)).as_bool() }).then_some(h)
}

/// Lets Tab, Enter and Escape work. True if the message has been dealt with.
pub fn handles(message: &MSG) -> bool {
    window().is_some_and(|h| unsafe { IsDialogMessageW(h, message).as_bool() })
}

pub fn register() {
    unsafe {
        let font = CreateFontW(-16, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let (paper, field) = (CreateSolidBrush(PAPER), CreateSolidBrush(FIELD));
        PAPERS.set((paper.0 as isize, field.0 as isize, font.0 as isize));
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: paper,
            lpszClassName: w!("SynoramaConnect"),
            ..Default::default()
        };
        RegisterClassW(&class);
    }
}

pub fn open(which: usize, address: &str, has_key: bool) {
    unsafe {
        if let Some(h) = window() {
            let _ = DestroyWindow(h);
        }
        let (w, h) = (460, 300);
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - w) / 2, GetSystemMetrics(SM_CYSCREEN) / 3);
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let title = HSTRING::from(format!("Connect to {}", NAMES[which]));
        let Ok(window) = CreateWindowExW(WS_EX_TOPMOST, w!("SynoramaConnect"), &title, style, x, y, w, h, None, None, None, None) else { return };
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), 4);
        let part = |class: PCWSTR, text: &str, style: WINDOW_STYLE, (x, y, w, h): (i32, i32, i32, i32), id: i32| {
            let made = CreateWindowExW(Default::default(), class, &HSTRING::from(text), WS_CHILD | WS_VISIBLE | style, x, y, w, h, Some(window), Some(HMENU(id as isize as _)), None, None).ok()?;
            SendMessageW(made, WM_SETFONT, Some(WPARAM(PAPERS.get().2 as usize)), Some(LPARAM(1)));
            Some(made)
        };
        let port = [7878, 8989][which];
        let edit = WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        part(w!("STATIC"), &format!("Address, for example 192.168.1.20:{port}"), Default::default(), (16, 12, 410, 22), 0);
        let first = part(w!("EDIT"), address, edit, (16, 36, 410, 24), ADDRESS);
        let about = if has_key { "API key (leave empty to keep the saved one)" } else { "API key" };
        part(w!("STATIC"), about, Default::default(), (16, 74, 410, 22), 0);
        part(w!("EDIT"), "", edit | WINDOW_STYLE(ES_PASSWORD as u32), (16, 98, 410, 24), KEY);
        let help = format!("You will find the key in {} under Settings, General. It is stored encrypted on this PC and sent only to this address. An empty address disconnects.", NAMES[which]);
        part(w!("STATIC"), &help, Default::default(), (16, 134, 410, 66), 0);
        // 1 = the button Enter presses.
        part(w!("BUTTON"), "Connect", WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), (326, 210, 100, 32), 1);
        WINDOW.set((window.0 as isize, which));
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        if let Some(edit) = first {
            // 0xB1 = EM_SETSEL: select what is there, so typing replaces it.
            SendMessageW(edit, 0xB1, Some(WPARAM(0)), Some(LPARAM(-1)));
            let _ = SetFocus(Some(edit));
        }
    }
}

extern "system" fn procedure(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                let dc = HDC(wparam.0 as _);
                let edit = msg == WM_CTLCOLOREDIT;
                SetTextColor(dc, COLORREF(if edit { 0x00ffffff } else { 0x00c0c0c0 }));
                SetBkColor(dc, if edit { FIELD } else { PAPER });
                return LRESULT(if edit { PAPERS.get().1 } else { PAPERS.get().0 });
            }
            // 1 = Enter or the button, 2 = Escape
            WM_COMMAND if wparam.0 & 0xffff == 1 => {
                let read = |id: i32| {
                    let mut buffer = [0u16; 300];
                    let n = GetDlgItemTextW(hwnd, id, &mut buffer) as usize;
                    String::from_utf16_lossy(&buffer[..n]).trim().to_string()
                };
                let why = crate::server_typed(WINDOW.get().1, &read(ADDRESS), &read(KEY));
                if why.is_empty() {
                    let _ = DestroyWindow(hwnd);
                } else {
                    MessageBoxW(Some(hwnd), &HSTRING::from(why), w!("Synorama"), MB_OK | MB_ICONINFORMATION);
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
