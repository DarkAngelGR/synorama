//! Speakers, volume per app, and headphones coming and going. Runs on its own thread and
//! sleeps until asked, so it costs nothing while the sound page is closed.
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Variant::VT_CLSID;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub current: bool,
}

#[derive(Clone)]
pub struct AppVolume {
    pub name: String,
    pub level: f32,
    pub muted: bool,
}

#[derive(Clone)]
pub struct Notice {
    pub icon: &'static str,
    pub text: String,
}

enum Ask {
    Refresh,
    Use(String),
    Level(String, f32),
    Mute(String, bool),
    Plugged(String, bool),
}

#[derive(Default)]
struct Shared {
    view: Option<(Vec<Device>, Vec<AppVolume>)>,
    notices: Vec<Notice>,
}

#[derive(Default)]
pub struct Mixer {
    pub devices: Vec<Device>,
    pub apps: Vec<AppVolume>,
    shared: Arc<Mutex<Shared>>,
    asks: Option<Sender<Ask>>,
}

impl Mixer {
    /// `message` is posted to `main` whenever there is something new to pick up.
    pub fn start(main: HWND, message: u32) -> Mixer {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (asks, inbox) = channel::<Ask>();
        let (output, to_self, main) = (shared.clone(), asks.clone(), main.0 as isize);
        std::thread::spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
            let Ok(all) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return };
            let watch: IMMNotificationClient = Watch(Mutex::new(to_self)).into();
            let _ = all.RegisterEndpointNotificationCallback(&watch);
            let mut recent: HashMap<String, (bool, Instant)> = HashMap::new();
            let mut waiting = VecDeque::new();
            loop {
                if waiting.is_empty() {
                    let Ok(ask) = inbox.recv() else { break };
                    waiting.push_back(ask);
                }
                waiting.extend(inbox.try_iter());
                let Some(ask) = waiting.pop_front() else { continue };
                // While a slider moves, only its newest position matters.
                if matches!(&ask, Ask::Level(name, _) if waiting.iter().any(|w| matches!(w, Ask::Level(n, _) if n == name))) {
                    continue;
                }
                let mut notice = None;
                match ask {
                    Ask::Refresh => {}
                    Ask::Use(id) => {
                        if let Err(e) = use_device(&all, &id) {
                            crate::config::log(&format!("could not switch speakers: {e}"));
                            notice = Some(Notice { icon: "\u{E7BA}", text: "Could not switch speakers".into() });
                        }
                    }
                    Ask::Level(name, level) => each_session(&all, |n, s| {
                        if n == name {
                            let _ = s.SetMasterVolume(level, std::ptr::null());
                        }
                    }),
                    Ask::Mute(name, mute) => each_session(&all, |n, s| {
                        if n == name {
                            let _ = s.SetMute(mute, std::ptr::null());
                        }
                    }),
                    Ask::Plugged(id, on) => notice = plugged(&all, &id, on, &mut recent),
                }
                if let Ok(mut out) = output.lock() {
                    out.view = Some((devices(&all), apps(&all)));
                    out.notices.extend(notice);
                }
                let _ = PostMessageW(Some(HWND(main as _)), message, WPARAM(0), LPARAM(0));
            }
            let _ = all.UnregisterEndpointNotificationCallback(&watch);
        });
        Mixer { shared, asks: Some(asks), ..Default::default() }
    }

    fn ask(&self, ask: Ask) {
        if let Some(asks) = &self.asks {
            let _ = asks.send(ask);
        }
    }

    pub fn refresh(&self) {
        self.ask(Ask::Refresh);
    }

    /// Takes in what the thread has read. `hold` keeps the levels still while one is being dragged.
    pub fn collect(&mut self, hold: bool) -> Vec<Notice> {
        let Ok(mut s) = self.shared.lock() else { return Vec::new() };
        if let Some((devices, apps)) = s.view.take() {
            self.devices = devices;
            if !hold {
                self.apps = apps;
            }
        }
        std::mem::take(&mut s.notices)
    }

    pub fn use_device(&mut self, i: usize) {
        if let Some(id) = self.devices.get(i).map(|d| d.id.clone()) {
            self.ask(Ask::Use(id));
        }
    }

    pub fn set_level(&mut self, name: &str, level: f32) {
        let level = level.clamp(0.0, 1.0);
        if let Some(a) = self.apps.iter_mut().find(|a| a.name == name) {
            a.level = level;
            self.ask(Ask::Level(name.into(), level));
        }
    }

    pub fn toggle_mute(&mut self, i: usize) {
        if let Some(a) = self.apps.get_mut(i) {
            a.muted = !a.muted;
            let ask = Ask::Mute(a.name.clone(), a.muted);
            self.ask(ask);
        }
    }
}

// ---------- reading ----------

const ABOUT_DEVICE: GUID = GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0);
const ABOUT_ADAPTER: GUID = GUID::from_u128(0x026e516e_b814_414b_83cd_856d6fef4822);
const ABOUT_ENDPOINT: GUID = GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e);
const CONTAINER: GUID = GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c);
const BLUETOOTH_BATTERY: GUID = GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5);

unsafe fn property(d: &IMMDevice, fmtid: GUID, pid: u32) -> Option<PROPVARIANT> {
    d.OpenPropertyStore(STGM_READ).ok()?.GetValue(&PROPERTYKEY { fmtid, pid }).ok()
}

unsafe fn text(d: &IMMDevice, fmtid: GUID, pid: u32) -> Option<String> {
    let raw = PropVariantToStringAlloc(&property(d, fmtid, pid)?).ok()?;
    let s = raw.to_string().ok();
    CoTaskMemFree(Some(raw.0.cast()));
    s.filter(|s| !s.is_empty())
}

unsafe fn id_of(d: &IMMDevice) -> Option<String> {
    let raw = d.GetId().ok()?;
    let s = raw.to_string().ok();
    CoTaskMemFree(Some(raw.0.cast()));
    s
}

unsafe fn outputs(all: &IMMDeviceEnumerator) -> Vec<IMMDevice> {
    let Ok(list) = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return Vec::new() };
    (0..list.GetCount().unwrap_or(0)).filter_map(|i| list.Item(i).ok()).collect()
}

unsafe fn devices(all: &IMMDeviceEnumerator) -> Vec<Device> {
    let current = all.GetDefaultAudioEndpoint(eRender, eMultimedia).ok().and_then(|d| id_of(&d));
    outputs(all)
        .iter()
        .filter_map(|d| {
            let id = id_of(d)?;
            Some(Device { name: text(d, ABOUT_DEVICE, 14)?, current: Some(&id) == current.as_ref(), id })
        })
        .collect()
}

/// Program names come from the system's process list, so no process (a game, say) is ever opened.
unsafe fn process_names() -> HashMap<u32, String> {
    let mut names = HashMap::new();
    let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return names };
    let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = Process32FirstW(list, &mut p).is_ok();
    while more {
        let end = p.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
        names.insert(p.th32ProcessID, friendly(&String::from_utf16_lossy(&p.szExeFile[..end])));
        more = Process32NextW(list, &mut p).is_ok();
    }
    let _ = CloseHandle(list);
    names
}

fn friendly(exe: &str) -> String {
    let stem = exe.strip_suffix(".exe").or(exe.strip_suffix(".EXE")).unwrap_or(exe);
    match stem.to_lowercase().as_str() {
        "msedge" => "Edge".into(),
        "msedgewebview2" => "Web apps".into(),
        "valorant-win64-shipping" => "Valorant".into(),
        "leagueclient" | "leagueclientux" | "leagueclientuxrender" => "League client".into(),
        "vlc" => "VLC".into(),
        "obs64" => "OBS".into(),
        _ => {
            let mut c = stem.chars();
            c.next().map(|first| first.to_uppercase().chain(c).collect()).unwrap_or_default()
        }
    }
}

/// Visits every app sound session, under the name it is shown by.
unsafe fn each_session(all: &IMMDeviceEnumerator, mut visit: impl FnMut(String, &ISimpleAudioVolume)) {
    let names = process_names();
    for d in outputs(all) {
        let Ok(manager) = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
        let Ok(list) = manager.GetSessionEnumerator() else { continue };
        for i in 0..list.GetCount().unwrap_or(0) {
            let Ok(session) = list.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            if session.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                continue;
            }
            let name = if session.IsSystemSoundsSession() == S_OK {
                "System sounds".to_string()
            } else {
                // GetProcessId reports a harmless warning code for shared sessions.
                let Some(name) = session.GetProcessId().ok().filter(|pid| *pid != std::process::id()).and_then(|pid| names.get(&pid)) else { continue };
                name.clone()
            };
            if let Ok(volume) = session.cast::<ISimpleAudioVolume>() {
                visit(name, &volume);
            }
        }
    }
}

unsafe fn apps(all: &IMMDeviceEnumerator) -> Vec<AppVolume> {
    let mut found: Vec<AppVolume> = Vec::new();
    each_session(all, |name, s| {
        if let (Ok(level), Ok(muted)) = (s.GetMasterVolume(), s.GetMute()) {
            match found.iter_mut().find(|a| a.name == name) {
                // An app with several sessions shows as its loudest.
                Some(a) => (a.level, a.muted) = (a.level.max(level), a.muted && muted.as_bool()),
                None => found.push(AppVolume { name, level, muted: muted.as_bool() }),
            }
        }
    });
    found.sort_by_key(|a| (a.name == "System sounds", a.name.to_lowercase()));
    found
}

// ---------- switching speakers ----------

// Windows has no public call for this. This is the one its own sound settings use, and the same
// one other speaker switchers rely on. Only the eleventh entry is used; the rest keep its place.
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn unused0(&self) -> HRESULT;
    fn unused1(&self) -> HRESULT;
    fn unused2(&self) -> HRESULT;
    fn unused3(&self) -> HRESULT;
    fn unused4(&self) -> HRESULT;
    fn unused5(&self) -> HRESULT;
    fn unused6(&self) -> HRESULT;
    fn unused7(&self) -> HRESULT;
    fn unused8(&self) -> HRESULT;
    fn unused9(&self) -> HRESULT;
    fn set_default_endpoint(&self, id: PCWSTR, role: i32) -> HRESULT;
}

unsafe fn use_device(all: &IMMDeviceEnumerator, id: &str) -> Result<()> {
    const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    let policy: IPolicyConfig = CoCreateInstance(&CLIENT, None, CLSCTX_ALL)?;
    let id = HSTRING::from(id);
    // Calls follow along only if they were using the same speakers, so a separate headset stays put.
    let now = |role| all.GetDefaultAudioEndpoint(eRender, role).ok().and_then(|d| id_of(&d));
    let calls_too = now(eCommunications) == now(eMultimedia);
    let roles = [eConsole, eMultimedia, eCommunications];
    for role in &roles[..if calls_too { 3 } else { 2 }] {
        policy.set_default_endpoint(PCWSTR(id.as_ptr()), role.0).ok()?;
    }
    Ok(())
}

// ---------- headphones ----------

#[implement(IMMNotificationClient)]
struct Watch(Mutex<Sender<Ask>>);

impl IMMNotificationClient_Impl for Watch_Impl {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, state: DEVICE_STATE) -> Result<()> {
        if let (Ok(id), Ok(to)) = (unsafe { id.to_string() }, self.0.lock()) {
            let _ = to.send(Ask::Plugged(id, state == DEVICE_STATE_ACTIVE));
        }
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

unsafe fn plugged(all: &IMMDeviceEnumerator, id: &str, on: bool, recent: &mut HashMap<String, (bool, Instant)>) -> Option<Notice> {
    let device = all.GetDevice(&HSTRING::from(id)).ok()?;
    if device.cast::<IMMEndpoint>().ok()?.GetDataFlow().ok()? != eRender {
        return None;
    }
    // Monitors come and go whenever the screen sleeps (8 and 9 are digital and display sound).
    let form = property(&device, ABOUT_ENDPOINT, 0).and_then(|v| PropVariantToUInt32(&v).ok());
    if matches!(form, Some(8 | 9)) {
        return None;
    }
    let name = text(&device, ABOUT_ADAPTER, 2).or_else(|| text(&device, ABOUT_DEVICE, 14))?;
    // One headset often appears as two devices; say it once.
    let known = recent.insert(name.clone(), (on, Instant::now()));
    if known.is_some_and(|(was, at)| was == on && at.elapsed() < Duration::from_secs(6)) {
        return None;
    }
    let text = if on {
        // Bluetooth headsets report their charge a moment after connecting.
        let container = container_of(&device);
        let charge = container.filter(|_| has_bluetooth_node(container)).and_then(|c| {
            std::thread::sleep(Duration::from_millis(1200));
            bluetooth_battery(c)
        });
        match charge {
            Some(percent) => format!("{name}  ·  {percent}%"),
            None => format!("{name} connected"),
        }
    } else {
        format!("{name} disconnected")
    };
    Some(Notice { icon: "\u{E7F6}", text })
}

/// The id shared by every part of one physical device.
unsafe fn container_of(d: &IMMDevice) -> Option<GUID> {
    let v = property(d, CONTAINER, 2)?;
    let inner = &v.Anonymous.Anonymous;
    (inner.vt == VT_CLSID && !inner.Anonymous.puuid.is_null()).then(|| *inner.Anonymous.puuid)
}

unsafe fn node_property<const N: usize>(node: u32, fmtid: GUID, pid: u32) -> Option<[u8; N]> {
    let (mut kind, mut size, mut value) = (Default::default(), N as u32, [0u8; N]);
    let key = DEVPROPKEY { fmtid, pid };
    (CM_Get_DevNode_PropertyW(node, &key, &mut kind, Some(value.as_mut_ptr()), &mut size, 0) == CR_SUCCESS && size as usize == N).then_some(value)
}

/// Every connected Bluetooth node that belongs to this physical device.
unsafe fn bluetooth_nodes(container: GUID) -> Vec<u32> {
    let mut nodes = Vec::new();
    for family in [w!("BTHENUM"), w!("BTHHFENUM"), w!("BTHLE"), w!("BTHLEDEVICE")] {
        let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
        let mut size = 0;
        if CM_Get_Device_ID_List_SizeW(&mut size, family, flags) != CR_SUCCESS || size < 2 {
            continue;
        }
        let mut ids = vec![0u16; size as usize];
        if CM_Get_Device_ID_ListW(family, &mut ids, flags) != CR_SUCCESS {
            continue;
        }
        for id in ids.split(|&c| c == 0).filter(|id| !id.is_empty()) {
            let id: Vec<u16> = id.iter().copied().chain([0]).collect();
            let mut node = 0;
            if CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS {
                let owner = node_property::<16>(node, CONTAINER, 2).map(|b| std::mem::transmute::<[u8; 16], GUID>(b));
                if owner == Some(container) {
                    nodes.push(node);
                }
            }
        }
    }
    nodes
}

unsafe fn has_bluetooth_node(container: Option<GUID>) -> bool {
    container.is_some_and(|c| !bluetooth_nodes(c).is_empty())
}

unsafe fn bluetooth_battery(container: GUID) -> Option<u8> {
    bluetooth_nodes(container).into_iter().find_map(|n| node_property::<1>(n, BLUETOOTH_BATTERY, 2)).map(|b| b[0]).filter(|b| (1..=100).contains(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_nicely() {
        assert_eq!(friendly("Discord.exe"), "Discord");
        assert_eq!(friendly("chrome.exe"), "Chrome");
        assert_eq!(friendly("VALORANT-Win64-Shipping.exe"), "Valorant");
        assert_eq!(friendly("LeagueClientUxRender.exe"), "League client");
        assert_eq!(friendly(""), "");
    }

    /// Reads this PC's real speakers and apps, and re-selects the speaker already in use.
    #[test]
    #[ignore]
    fn live_speakers_and_apps() {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let found = devices(&all);
            for d in &found {
                println!("device: {} current={}", d.name, d.current);
            }
            for a in apps(&all) {
                println!("app: {} {:.2} muted={}", a.name, a.level, a.muted);
            }
            for d in outputs(&all) {
                let c = container_of(&d);
                println!("{:?} bluetooth={} battery={:?}", text(&d, ABOUT_ADAPTER, 2), has_bluetooth_node(c), c.and_then(|c| bluetooth_battery(c)));
            }
            let current = found.iter().find(|d| d.current).expect("a default speaker");
            use_device(&all, &current.id).unwrap();
            assert!(devices(&all).iter().any(|d| d.current && d.id == current.id));
        }
    }
}
