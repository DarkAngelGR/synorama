//! The colours of the small windows made of Windows' own controls.
use crate::draw::light;
use std::cell::Cell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// Background, text field, text, and softer text. First dark, then light. Written 0xBBGGRR.
const COLOURS: [[u32; 4]; 2] = [[0x1c1818, 0x302a2a, 0xf2f2f2, 0xc0c0c0], [0xf8f6f6, 0xffffff, 0x1e1c1c, 0x605a5a]];

thread_local! {
    static BRUSHES: Cell<[[isize; 2]; 2]> = const { Cell::new([[0; 2]; 2]) };
}

fn brush(field: bool) -> HBRUSH {
    let (look, which) = (light() as usize, field as usize);
    let mut all = BRUSHES.get();
    if all[look][which] == 0 {
        all[look][which] = unsafe { CreateSolidBrush(COLORREF(COLOURS[look][which])) }.0 as isize;
        BRUSHES.set(all);
    }
    HBRUSH(all[look][which] as _)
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
    let (dc, c) = (HDC(wparam.0 as _), COLOURS[light() as usize]);
    unsafe {
        SetTextColor(dc, COLORREF(c[if soft { 3 } else { 2 }]));
        SetBkColor(dc, COLORREF(c[field as usize]));
    }
    LRESULT(brush(field).0 as isize)
}

pub fn title_bar(hwnd: HWND) {
    let dark = BOOL::from(!light());
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), 4);
    }
}
