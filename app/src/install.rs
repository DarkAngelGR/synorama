//! Puts Synorama in its place, and takes it away again. Only for this user, so no admin rights:
//! the program, a Start menu entry, and a line in Windows' list of installed apps.
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LISTED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Synorama");
const PAPERS: [(&str, &str); 2] = [("LICENSE.txt", include_str!("../../LICENSE")), ("THIRD-PARTY.txt", include_str!("../../THIRD-PARTY.md"))];

/// "v1.2.3" as numbers that can be compared.
pub fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next().unwrap_or(Some(0))?];
    parts.next().is_none().then_some(all)
}

pub fn is_newer(version: &str, than: &str) -> bool {
    matches!((numbers(version), numbers(than)), (Some(a), Some(b)) if a > b)
}

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?).join("Programs").join("Synorama"))
}

fn program() -> Option<PathBuf> {
    Some(folder()?.join("Synorama.exe"))
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Is this the installed copy?
pub fn is_this() -> bool {
    matches!((std::env::current_exe(), program()), (Ok(a), Some(b)) if same(&a, &b))
}

/// The version in Windows' list, if the program is still there too.
pub fn installed() -> Option<String> {
    program().filter(|p| p.is_file())?;
    let (mut text, mut size) = ([0u16; 32], 64u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, LISTED, w!("DisplayVersion"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size)).ok().ok()? };
    Some(String::from_utf16_lossy(&text).trim_matches('\0').to_string())
}

fn write(name: PCWSTR, text: &str) -> Result<()> {
    let value: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, LISTED, name, REG_SZ.0, Some(value.as_ptr().cast()), (value.len() * 2) as u32).ok() }
}

fn write_number(name: PCWSTR, value: u32) -> Result<()> {
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, LISTED, name, REG_DWORD.0, Some((&value as *const u32).cast()), 4).ok() }
}

fn shortcut() -> Result<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Programs, KNOWN_FOLDER_FLAG(0), None)?;
        let folder = path.to_string().unwrap_or_default();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(PathBuf::from(folder).join("Synorama.lnk"))
    }
}

/// Copies this program to its place and adds it to the Start menu and the list of apps.
pub fn install() -> std::result::Result<PathBuf, String> {
    let (folder, program) = folder().zip(program()).ok_or("Windows did not say where apps go.")?;
    let bytes = std::env::current_exe().and_then(std::fs::read).map_err(|e| format!("Could not read the program: {e}"))?;
    let put = || -> std::io::Result<()> {
        std::fs::create_dir_all(&folder)?;
        for (name, text) in PAPERS {
            std::fs::write(folder.join(name), text)?;
        }
        // Never half a program: it is written beside the old one, then takes its place.
        let fresh = folder.join("Synorama.new");
        std::fs::write(&fresh, &bytes)?;
        let mut tries = 0;
        while let Err(e) = std::fs::rename(&fresh, &program) {
            tries += 1;
            if tries > 20 {
                let _ = std::fs::remove_file(&fresh);
                return Err(e);
            }
            // The old copy may still be closing.
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        Ok(())
    };
    if !is_this() {
        put().map_err(|e| format!("Could not copy Synorama to {}: {e}", folder.display()))?;
    }
    let register = || -> Result<()> {
        let exe = program.to_string_lossy();
        write(w!("DisplayName"), "Synorama")?;
        write(w!("DisplayVersion"), VERSION)?;
        write(w!("Publisher"), "DarkAngelGR")?;
        write(w!("DisplayIcon"), &exe)?;
        write(w!("InstallLocation"), &folder.to_string_lossy())?;
        write(w!("URLInfoAbout"), crate::online::PAGE)?;
        write(w!("UninstallString"), &format!("\"{exe}\" --uninstall"))?;
        write(w!("QuietUninstallString"), &format!("\"{exe}\" --uninstall --quiet"))?;
        write_number(w!("NoModify"), 1)?;
        write_number(w!("NoRepair"), 1)?;
        write_number(w!("EstimatedSize"), (bytes.len() / 1024) as u32)?;
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(program.as_path()))?;
            link.SetWorkingDirectory(&HSTRING::from(folder.as_path()))?;
            link.SetDescription(w!("Island, widgets and live wallpapers"))?;
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(shortcut()?.as_path()), true)
        }
    };
    register().map_err(|e| format!("Synorama was copied, but Windows did not list it: {}", e.message()))?;
    // It may still point at a copy somewhere else.
    if crate::starts_with_windows() {
        crate::set_start_with_windows(Some(&program));
    }
    Ok(program)
}

/// A program of Windows itself, by its full path. By name alone, one beside Synorama would win.
pub fn of_windows(name: &str) -> PathBuf {
    let mut text = [0u16; 260];
    let used = unsafe { GetSystemWindowsDirectoryW(Some(&mut text)) } as usize;
    PathBuf::from(String::from_utf16_lossy(text.get(..used).unwrap_or_default())).join(name)
}

pub fn start(program: &Path, argument: &str) -> bool {
    let mut command = std::process::Command::new(program);
    if !argument.is_empty() {
        command.arg(argument);
    }
    command.spawn().is_ok()
}

/// A question or a message, before there is any other window.
pub fn say(text: &str, buttons: MESSAGEBOX_STYLE) -> bool {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Synorama"), buttons | MB_SETFOREGROUND | MB_TOPMOST) == IDYES }
}

// Both token queries below return a header and one SID pointing into the same buffer.
#[repr(C)]
struct TokenInfo<T> {
    header: T,
    sid: [u8; SECURITY_MAX_SID_SIZE as usize],
}

unsafe fn token_info<T: Default>(process: HANDLE, kind: TOKEN_INFORMATION_CLASS) -> Result<Box<TokenInfo<T>>> {
    let mut token = HANDLE::default();
    OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
    let token = Owned::new(token);
    let mut data = Box::new(TokenInfo { header: T::default(), sid: [0; SECURITY_MAX_SID_SIZE as usize] });
    let mut size = size_of::<TokenInfo<T>>() as u32;
    GetTokenInformation(*token, kind, Some(std::ptr::from_mut(&mut *data).cast()), size, &mut size)?;
    Ok(data)
}

/// Scope the mutex to this sign-in and require medium integrity to create its namespace.
fn namespace(name: PCWSTR) -> Result<HANDLE> {
    unsafe {
        let logon = token_info::<TOKEN_GROUPS>(GetCurrentProcess(), TokenLogonSid)?;
        let mut bytes = [0u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(4)];
        let medium = PSID(bytes.as_mut_ptr().cast());
        let mut size = size_of_val(&bytes) as u32;
        CreateWellKnownSid(WinMediumLabelSid, None, Some(medium), &mut size)?;
        let mut boundary = CreateBoundaryDescriptorW(name, 0);
        if boundary.is_invalid() {
            return Err(Error::from_win32());
        }
        let mut open = || {
            AddSIDToBoundaryDescriptor(&mut boundary, logon.header.Groups[0].Sid)?;
            AddIntegrityLabelToBoundaryDescriptor(&mut boundary, medium)?;
            let mut handle = CreatePrivateNamespaceW(None, boundary.0, name);
            if handle.is_invalid() && GetLastError() == ERROR_ALREADY_EXISTS {
                handle = OpenPrivateNamespaceW(boundary.0, name);
            }
            if handle.is_invalid() { Err(Error::from_win32()) } else { Ok(handle) }
        };
        let result = open();
        DeleteBoundaryDescriptor(boundary);
        result
    }
}

/// The handles stay open for the life of this process, including during an update.
pub fn take_mutex() -> Result<(HANDLE, bool)> {
    unsafe {
        namespace(w!("SynoramaSession"))?;
        let turn = CreateMutexW(None, true, w!("SynoramaSession\\Running"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS && !matches!(WaitForSingleObject(turn, 0), WAIT_ABANDONED | WAIT_OBJECT_0) {
            // Keep the old name in being too: the copy starting up may be the one that stays.
            let _ = CreateMutexW(None, false, w!("Local\\SynoramaRust"));
            return Ok((turn, true));
        }
        // Versions through 1.2.1 only know the old name. Keep supporting handover,
        // but never let that name alone (or access denied) prevent startup.
        if let Ok(legacy) = CreateMutexW(None, true, w!("Local\\SynoramaRust")) {
            if GetLastError() == ERROR_ALREADY_EXISTS && running().is_some() {
                return Ok((legacy, true));
            }
        }
        Ok((turn, false))
    }
}

/// Where the copy that owns this window was started from.
fn origin(window: HWND) -> Option<PathBuf> {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        let handle = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?);
        let level = token_info::<TOKEN_MANDATORY_LABEL>(*handle, TokenIntegrityLevel).ok()?;
        let sid = level.header.Label.Sid;
        let rid = GetSidSubAuthority(sid, u32::from(*GetSidSubAuthorityCount(sid)).checked_sub(1)?);
        if *rid < windows::Win32::System::SystemServices::SECURITY_MANDATORY_MEDIUM_RID as u32 {
            return None;
        }
        let (mut name, mut size) = ([0u16; 1024], 1024u32);
        QueryFullProcessImageNameW(*handle, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut size).ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&name[..size as usize])))
    }
}

#[derive(Clone, Copy)]
pub enum Running {
    /// The same program: show that one.
    This(HWND),
    /// Another copy, perhaps an older one.
    Other(HWND),
}

pub fn running() -> Option<Running> {
    let window = unsafe { FindWindowW(w!("SynoramaMain"), None) }.ok()?;
    let other = !same(&origin(window)?, &std::env::current_exe().ok()?);
    Some(if other { Running::Other(window) } else { Running::This(window) })
}

/// Asks a running copy to end, and waits until it has. `turn` is what every copy holds.
pub fn close(window: HWND, turn: HANDLE) -> bool {
    unsafe {
        let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        wait(turn)
    }
}

pub fn wait(turn: HANDLE) -> bool {
    matches!(unsafe { WaitForSingleObject(turn, 15_000) }, WAIT_OBJECT_0 | WAIT_ABANDONED)
}

/// Takes everything away again. `quiet` asks nothing and keeps the settings.
pub fn uninstall(quiet: bool, turn: HANDLE, busy: bool) {
    if !quiet && !say("Remove Synorama from this PC?", MB_YESNO | MB_ICONQUESTION) {
        return;
    }
    let settings = !quiet && say("Also delete your settings and notes?\n\nChoose No if you may come back.", MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2);
    if let Some(Running::This(window) | Running::Other(window)) = running().filter(|_| busy) {
        if !close(window, turn) {
            if !quiet {
                say("Synorama is still running. Quit it from its tray icon, then try again.", MB_OK | MB_ICONWARNING);
            }
            return;
        }
    }
    let mut config = crate::Config::load(1920, 1.0);
    if !config.taskbar.0.is_empty() {
        crate::taskbar::restore(&mut config.taskbar);
        config.save();
    }
    crate::set_start_with_windows(None);
    if let Ok(link) = shortcut() {
        let _ = std::fs::remove_file(link);
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, LISTED);
    }
    let own = |base: &str| std::env::var_os(base).filter(|v| !v.is_empty()).map(|v| PathBuf::from(v).join("Synorama"));
    // Smaller copies of videos, and the taskbar helper. Explorer may hold that one until the next sign-in.
    if let Some(working) = own("LOCALAPPDATA") {
        let _ = std::fs::remove_dir_all(working);
    }
    if let Some(kept) = own("APPDATA").filter(|_| settings) {
        let _ = std::fs::remove_dir_all(kept);
    }
    if !quiet {
        say("Synorama has been removed.", MB_OK | MB_ICONINFORMATION);
    }
    if !is_this() {
        return;
    }
    let (Some(folder), Some(program)) = (folder(), program()) else { return };
    for (name, _) in PAPERS {
        let _ = std::fs::remove_file(folder.join(name));
    }
    let _ = remove_soon(&program, &folder).spawn();
}

/// A program cannot delete itself while it runs, so this waits a moment. The folder goes only if it is empty.
fn remove_soon(program: &Path, folder: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(of_windows("System32\\cmd.exe"));
    command
        .raw_arg("/d /s /c \"\"%SYNORAMA_WAIT%\" -n 3 127.0.0.1 >nul & del /q \"%SYNORAMA_FILE%\" & rmdir \"%SYNORAMA_FOLDER%\"\"")
        .env("SYNORAMA_WAIT", of_windows("System32\\ping.exe"))
        .env("SYNORAMA_FILE", program)
        .env("SYNORAMA_FOLDER", folder)
        .current_dir(of_windows("System32"))
        .creation_flags(CREATE_NO_WINDOW.0);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_mutex_is_private_and_detects_a_second_copy() {
        unsafe {
            let parent = std::env::var("SYNORAMA_TEST_PARENT").ok();
            let alias = format!("SynoramaTest{}", parent.clone().unwrap_or_else(|| std::process::id().to_string()));
            let name = HSTRING::from(format!("{alias}\\Running"));
            let public = HSTRING::from(format!("Local\\{alias}"));
            let _old = Owned::new(CreateMutexW(None, false, &public).unwrap());
            let alias = HSTRING::from(alias);
            let space = namespace(PCWSTR(alias.as_ptr())).unwrap();
            let mutex = Owned::new(CreateMutexW(None, true, &name).unwrap());
            if parent.is_some() {
                assert_eq!(GetLastError(), ERROR_ALREADY_EXISTS);
                assert_eq!(WaitForSingleObject(*mutex, 0), WAIT_TIMEOUT);
            } else {
                assert_ne!(GetLastError(), ERROR_ALREADY_EXISTS);
                // Run only this test in a second test harness, with the same boundary.
                let result = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "install::tests::session_mutex_is_private_and_detects_a_second_copy"])
                    .env("SYNORAMA_TEST_PARENT", std::process::id().to_string())
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .status().unwrap();
                assert!(result.success());
            }
            drop(mutex);
            ClosePrivateNamespace(space, 0);
        }
    }

    #[test]
    fn the_program_is_cleared_away() {
        let folder = std::env::temp_dir().join(format!("synorama test & co {}", std::process::id()));
        let program = folder.join("Synorama.exe");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&program, "x").unwrap();
        // Anything else in the folder is not ours to remove.
        std::fs::write(folder.join("other.txt"), "x").unwrap();
        remove_soon(&program, &folder).status().unwrap();
        assert!(!program.exists() && folder.join("other.txt").exists());
        std::fs::remove_file(folder.join("other.txt")).unwrap();
        remove_soon(&program, &folder).status().unwrap();
        assert!(!folder.exists());
    }

    #[test]
    fn windows_programs_are_found() {
        for name in ["explorer.exe", "System32\\cmd.exe", "System32\\ping.exe"] {
            assert!(of_windows(name).is_absolute() && of_windows(name).is_file(), "{name}");
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(is_newer("v1.10.0", "1.9.3") && is_newer("2.0", "1.9.9") && is_newer("1.1.1", "1.1.0"));
        assert!(!is_newer("1.1.0", "1.1.0") && !is_newer("1.0.9", "1.1.0"));
        for odd in ["", "v", "1", "1.2.3.4", "1.2.x", "nightly", "1.2.3-beta", "-1.0.0"] {
            assert!(!is_newer(odd, "0.0.1"), "{odd}");
        }
        assert!(numbers(VERSION).is_some());
    }
}
