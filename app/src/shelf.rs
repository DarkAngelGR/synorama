//! A place to park files. It only remembers where they are: originals are never moved or deleted.
use crate::config;
use crate::draw::Factories;
use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

const KEEP: usize = 40;

pub struct Item {
    pub path: PathBuf,
    pub name: String,
    folder: bool,
    pub icon: Option<IWICBitmapSource>,
}

#[derive(Default)]
pub struct Shelf {
    pub items: Vec<Item>,
}

/// The icon for this kind of file. Looks at the name only, so a slow drive cannot stall Synorama.
fn icon(f: &Factories, path: &Path, folder: bool) -> Option<IWICBitmapSource> {
    unsafe {
        let mut info = SHFILEINFOW::default();
        let kind = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        SHGetFileInfoW(&HSTRING::from(path), kind, Some(&mut info), size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES);
        if info.hIcon.is_invalid() {
            return None;
        }
        let bitmap = f.wic.CreateBitmapFromHICON(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        let converter = f.wic.CreateFormatConverter().ok()?;
        converter.Initialize(&bitmap.ok()?, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        converter.cast().ok()
    }
}

impl Shelf {
    pub fn load(f: &Factories) -> Shelf {
        let mut shelf = Shelf::default();
        for line in config::load_shelf().lines() {
            if let Some((kind, path)) = line.split_once('|') {
                shelf.push(f, PathBuf::from(path), kind == "D");
            }
        }
        shelf
    }

    /// Made-up entries for --snapshot.
    pub fn sample(f: &Factories) -> Shelf {
        let mut shelf = Shelf::default();
        for (name, folder) in [("Holiday photos", true), ("essay final.docx", false), ("clip.mp4", false), ("budget.xlsx", false), ("notes.txt", false), ("a rather long file name.pdf", false)] {
            shelf.push(f, PathBuf::from("C:\\sample").join(name), folder);
        }
        shelf
    }

    fn push(&mut self, f: &Factories, path: PathBuf, folder: bool) {
        if self.items.len() >= KEEP || self.items.iter().any(|i| i.path == path) {
            return;
        }
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let icon = icon(f, &path, folder);
        self.items.push(Item { path, name, folder, icon });
    }

    pub fn add(&mut self, f: &Factories, paths: Vec<PathBuf>) {
        for path in paths {
            let folder = path.is_dir();
            self.push(f, path, folder);
        }
        self.save();
    }

    /// Takes the entry off the shelf. The file itself is untouched.
    pub fn remove(&mut self, i: usize) {
        if i < self.items.len() {
            self.items.remove(i);
            self.save();
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.save();
    }

    fn save(&self) {
        let lines: Vec<String> = self.items.iter().map(|i| format!("{}|{}", if i.folder { "D" } else { "F" }, i.path.display())).collect();
        config::save_shelf(&lines.join("\n"));
    }
}

/// Shows the file in Explorer.
pub fn reveal(path: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new(crate::install::of_windows("explorer.exe")).raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// A shell data object for the files, just like dragging them from Explorer.
fn data_object(paths: &[PathBuf]) -> Result<IDataObject> {
    unsafe {
        let ids: Vec<*const ITEMIDLIST> = paths.iter().map(|p| ILCreateFromPathW(&HSTRING::from(p.as_path())) as *const ITEMIDLIST).filter(|p| !p.is_null()).collect();
        let made = if ids.is_empty() {
            Err(Error::from(ERROR_FILE_NOT_FOUND))
        } else {
            SHCreateShellItemArrayFromIDLists(&ids).and_then(|items| items.BindToHandler(None, &BHID_DataObject))
        };
        ids.iter().for_each(|id| ILFree(Some(*id)));
        made
    }
}

/// Runs the drag until the mouse is released. Call while the app is not borrowed: it pumps messages.
/// Moving is not offered, so the original always stays where it is.
pub fn drag_out(paths: &[PathBuf]) -> Result<()> {
    let data = data_object(paths)?;
    unsafe { SHDoDragDrop(None, &data, None, DROPEFFECT_COPY | DROPEFFECT_LINK).map(drop) }
}

fn files_format() -> FORMATETC {
    FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}

fn files_in(data: &IDataObject) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        let Ok(mut medium) = data.GetData(&files_format()) else { return Vec::new() };
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let paths = (0..count)
            .map(|i| {
                let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                PathBuf::from(std::ffi::OsString::from_wide(&name[..n]))
            })
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        ReleaseStgMedium(&mut medium);
        paths
    }
}

/// What a drag over the island means to the app.
pub enum Drag {
    Over,
    Left,
    Dropped(Vec<PathBuf>),
}

#[implement(IDropTarget)]
pub struct Target {
    /// Returns false to refuse the drag.
    pub tell: fn(Drag) -> bool,
    pub welcome: std::cell::Cell<bool>,
}

impl Target_Impl {
    fn answer(&self, effect: *mut DROPEFFECT) {
        unsafe {
            let offered = *effect;
            *effect = match self.welcome.get() {
                true if offered.contains(DROPEFFECT_COPY) => DROPEFFECT_COPY,
                true if offered.contains(DROPEFFECT_LINK) => DROPEFFECT_LINK,
                _ => DROPEFFECT_NONE,
            };
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<'_, IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let files = data.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&files_format()) } == S_OK);
        self.welcome.set(files && (self.tell)(Drag::Over));
        self.answer(effect);
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.answer(effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if self.welcome.replace(false) {
            (self.tell)(Drag::Left);
        }
        Ok(())
    }

    fn Drop(&self, data: Ref<'_, IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.answer(effect);
        if self.welcome.replace(false) {
            (self.tell)(Drag::Dropped(data.as_ref().map(files_in).unwrap_or_default()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files go out through the same kind of object they come in through.
    #[test]
    fn files_survive_the_round_trip() {
        unsafe { OleInitialize(None).unwrap() };
        let folder = std::env::temp_dir().join(format!("synorama shelf test {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let paths = vec![folder.join("one.txt"), folder.join("two é.txt")];
        paths.iter().for_each(|p| std::fs::write(p, "x").unwrap());
        let data = data_object(&paths).unwrap();
        let back = files_in(&data);
        let _ = std::fs::remove_dir_all(&folder);
        let names = |v: &[PathBuf]| v.iter().map(|p| p.file_name().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(names(&back), names(&paths));
        assert!(data_object(&[PathBuf::from("C:\\no such folder\\nothing.txt")]).is_err());
    }
}
