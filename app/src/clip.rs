//! Clipboard history. Text only, kept in memory only: nothing is written to disk.
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;

const TEXT: u32 = 13; // CF_UNICODETEXT
const KEEP: usize = 50;
/// Longer pieces are left out rather than cut short.
const LONGEST: usize = 200_000;

#[derive(Default)]
pub struct Clips {
    pub items: Vec<String>,
}

impl Clips {
    /// Newest first; copying something again moves it to the top.
    pub fn add(&mut self, text: String) {
        if text.trim().is_empty() || text.len() > LONGEST {
            return;
        }
        self.items.retain(|t| *t != text);
        self.items.insert(0, text);
        self.items.truncate(KEEP);
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.items.len() {
            self.items.remove(i);
        }
    }
}

/// One tidy line to show in the list.
pub fn preview(text: &str) -> String {
    text.split_whitespace().take(40).collect::<Vec<_>>().join(" ").chars().take(120).collect()
}

struct Open;
impl Open {
    fn new(owner: HWND) -> Option<Open> {
        unsafe { OpenClipboard(Some(owner)).ok().map(|_| Open) }
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

pub enum Read {
    /// Another program is using the clipboard; try again shortly.
    Busy,
    Nothing,
    Text(String),
}

/// Password managers and browsers mark secrets with these formats; such copies are never read.
fn private() -> bool {
    unsafe {
        [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")]
            .into_iter()
            .any(|name| IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok())
    }
}

pub fn read(owner: HWND) -> Read {
    unsafe {
        if private() || IsClipboardFormatAvailable(TEXT).is_err() {
            return Read::Nothing;
        }
        let Some(_open) = Open::new(owner) else { return Read::Busy };
        // It may have changed while waiting for the clipboard.
        if private() {
            return Read::Nothing;
        }
        let allowed = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if IsClipboardFormatAvailable(allowed).is_ok() {
            let Ok(h) = GetClipboardData(allowed) else { return Read::Nothing };
            let h = HGLOBAL(h.0);
            let p = GlobalLock(h) as *const u32;
            let yes = !p.is_null() && GlobalSize(h) >= 4 && p.read_unaligned() != 0;
            let _ = GlobalUnlock(h);
            if !yes {
                return Read::Nothing;
            }
        }
        let Ok(h) = GetClipboardData(TEXT) else { return Read::Nothing };
        let h = HGLOBAL(h.0);
        let p = GlobalLock(h) as *const u16;
        if p.is_null() {
            return Read::Nothing;
        }
        let all = std::slice::from_raw_parts(p, GlobalSize(h) / 2);
        let text = &all[..all.iter().position(|&c| c == 0).unwrap_or(all.len())];
        let found = if text.len() > LONGEST { Read::Nothing } else { Read::Text(String::from_utf16_lossy(text)) };
        let _ = GlobalUnlock(h);
        found
    }
}

pub fn write(owner: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let Some(_open) = Open::new(owner) else { return false };
        let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) else { return false };
        let p = GlobalLock(h) as *mut u16;
        if p.is_null() {
            let _ = GlobalFree(Some(h));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
        let _ = GlobalUnlock(h);
        // On success Windows owns the memory.
        if EmptyClipboard().is_err() || SetClipboardData(TEXT, Some(HANDLE(h.0))).is_err() {
            let _ = GlobalFree(Some(h));
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_moves_repeats_up_and_has_a_limit() {
        let mut c = Clips::default();
        for i in 0..60 {
            c.add(format!("item {i}"));
        }
        assert_eq!(c.items.len(), KEEP);
        c.add("item 30".into());
        assert_eq!(c.items[0], "item 30");
        assert_eq!(c.items.len(), KEEP);
        c.add("  \n".into());
        assert_eq!(c.items[0], "item 30");
        c.remove(0);
        c.remove(999);
        assert_eq!(c.items[0], "item 59");
    }

    #[test]
    fn preview_is_one_line() {
        assert_eq!(preview("  let x = 1;\r\n\tlet y = 2;  "), "let x = 1; let y = 2;");
    }
}
