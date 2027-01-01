//! The colours of the small windows made of Windows' own controls.
use crate::themes;
use std::cell::Cell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// Background or text field. Windows writes colours the other way around.
fn back(field: bool) -> COLORREF {
    let t = themes::now();
    turned(if field { t.card[0] } else { t.window[1] })
}

fn turned(c: u32) -> COLORREF {
    COLORREF((c & 0xff) << 16 | c & 0xff00 | c >> 16 & 0xff)
}

thread_local! {
    /// A colour and its brush, for background and text field.
    static BRUSHES: Cell<[(u32, isize); 2]> = const { Cell::new([(0, 0); 2]) };
}

fn brush(field: bool) -> HBRUSH {
    let (colour, mut all) = (back(field), BRUSHES.get());
    let slot = &mut all[field as usize];
    if slot.1 == 0 || slot.0 != colour.0 {
        unsafe {
            if slot.1 != 0 {
                let _ = DeleteObject(HGDIOBJ(slot.1 as _));
            }
            *slot = (colour.0, CreateSolidBrush(colour).0 as isize);
        }
        BRUSHES.set(all);
    }
    HBRUSH(all[field as usize].1 as _)
}

/// The answer to WM_ERASEBKGND.
pub fn erase(hwnd: HWND, wparam: WPARAM) -> LRESULT {
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        FillRect(HDC(wparam.0 as _), &r, brush(false));
    }
    LRESULT(1)
}

/// The answer to WM_CTLCOLOREDIT and WM_CTLCOLORSTATIC.
pub fn control(wparam: WPARAM, field: bool, soft: bool) -> LRESULT {
    let (dc, t) = (HDC(wparam.0 as _), themes::now());
    unsafe {
        SetTextColor(dc, turned(if soft { t.quiet() } else { t.text }));
        SetBkColor(dc, back(field));
    }
    LRESULT(brush(field).0 as isize)
}

pub fn title_bar(hwnd: HWND) {
    let dark = BOOL::from(!themes::now().light);
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), 4);
    }
}
