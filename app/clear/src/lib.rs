//! The part of Synorama that Explorer loads when the see-through taskbar is turned on.
//! It uses the interface Visual Studio uses to look at a running program's layout (xamlOM.h),
//! finds the taskbar's background and changes its colour, blur and strength. Nothing else is touched.
//! When Synorama ends, for whatever reason, the background is put back.
#![allow(non_snake_case)]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use windows::core::*;
use windows::Foundation::{IReference, PropertyValue};
use windows::UI::Color;
use windows::UI::Core::{CoreDispatcher, CoreDispatcherPriority, DispatchedHandler};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WinRT::RoGetActivationFactory;

include!("shared.rs");

type Handle = u64;
/// Text that belongs to the caller.
type Borrowed = *const u16;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Relation {
    parent: Handle,
    child: Handle,
    index: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    file: Borrowed,
    line: u32,
    column: u32,
    position: u32,
    hash: Borrowed,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Element {
    handle: Handle,
    source: Source,
    kind: Borrowed,
    name: Borrowed,
    children: u32,
}

#[interface("AA7A8931-80E4-4FEC-8F3B-553F87B4966E")]
unsafe trait IVisualTreeServiceCallback: IUnknown {
    unsafe fn OnVisualTreeChange(&self, relation: Relation, element: Element, change: i32) -> HRESULT;
}

#[interface("BAD9EB88-AE77-4397-B948-5FA2DB0A19EA")]
unsafe trait IVisualTreeServiceCallback2: IVisualTreeServiceCallback {
    unsafe fn OnElementStateChanged(&self, element: Handle, state: i32, context: PCWSTR) -> HRESULT;
}

// The methods come in the order of Microsoft's headers, up to the last one that is used.
#[interface("A593B11A-D17F-48BB-8F66-83910731C8A5")]
unsafe trait IVisualTreeService: IUnknown {
    unsafe fn AdviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
}

#[interface("18C9E2B6-3F43-4116-9F2B-FF935D7770D2")]
unsafe trait IXamlDiagnostics: IUnknown {
    unsafe fn GetDispatcher(&self, dispatcher: *mut *mut c_void) -> HRESULT;
    unsafe fn GetUiLayer(&self, layer: *mut *mut c_void) -> HRESULT;
    unsafe fn GetApplication(&self, application: *mut *mut c_void) -> HRESULT;
    unsafe fn GetIInspectableFromHandle(&self, handle: Handle, object: *mut *mut c_void) -> HRESULT;
}

// windows.ui.xaml.h
#[interface("676D0BE9-B65C-41C6-BA40-58CF87F201C1")]
unsafe trait IUIElement: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn DesiredSize(&self, size: *mut [f32; 2]) -> HRESULT;
    unsafe fn AllowDrop(&self, value: *mut u8) -> HRESULT;
    unsafe fn SetAllowDrop(&self, value: u8) -> HRESULT;
    unsafe fn Opacity(&self, value: *mut f64) -> HRESULT;
    unsafe fn SetOpacity(&self, value: f64) -> HRESULT;
}

#[interface("5C526665-F60E-4912-AF59-5FE0680F089D")]
unsafe trait IDependencyObject: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn GetValue(&self, property: *mut c_void, value: *mut *mut c_void) -> HRESULT;
    unsafe fn SetValue(&self, property: *mut c_void, value: *mut c_void) -> HRESULT;
    unsafe fn ClearValue(&self, property: *mut c_void) -> HRESULT;
    unsafe fn ReadLocalValue(&self, property: *mut c_void, value: *mut *mut c_void) -> HRESULT;
    unsafe fn GetAnimationBaseValue(&self, property: *mut c_void, value: *mut *mut c_void) -> HRESULT;
    unsafe fn Dispatcher(&self, dispatcher: *mut *mut c_void) -> HRESULT;
}

#[interface("786F2B75-9AA0-454D-AE06-A2466E37C832")]
unsafe trait IShape: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn Fill(&self, brush: *mut *mut c_void) -> HRESULT;
    unsafe fn SetFill(&self, brush: *mut c_void) -> HRESULT;
}

// windows.ui.xaml.media.h
#[interface("D935CE0C-86F5-4DA6-8A27-B1619EF7F92B")]
unsafe trait ISolidColorBrushFactory: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn CreateInstanceWithColor(&self, colour: Color, brush: *mut *mut c_void) -> HRESULT;
}

#[interface("81A32568-F6CC-4013-8363-928AE23B7A61")]
unsafe trait IAcrylicBrushFactory: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn CreateInstance(&self, outer: *mut c_void, inner: *mut *mut c_void, brush: *mut *mut c_void) -> HRESULT;
}

#[interface("79BBCF4E-CD66-4F1B-A8B6-CD6D2977C18D")]
unsafe trait IAcrylicBrush: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn BackgroundSource(&self, value: *mut i32) -> HRESULT;
    unsafe fn SetBackgroundSource(&self, value: i32) -> HRESULT;
    unsafe fn TintColor(&self, value: *mut Color) -> HRESULT;
    unsafe fn SetTintColor(&self, value: Color) -> HRESULT;
    unsafe fn TintOpacity(&self, value: *mut f64) -> HRESULT;
    unsafe fn SetTintOpacity(&self, value: f64) -> HRESULT;
}

#[interface("C9645383-B19E-5AC0-86FF-3D90506DBCDA")]
unsafe trait IAcrylicBrush2: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn TintLuminosityOpacity(&self, value: *mut *mut c_void) -> HRESULT;
    unsafe fn SetTintLuminosityOpacity(&self, value: *mut c_void) -> HRESULT;
}

#[interface("03E432D9-B35C-4A79-811C-C5652004DA0E")]
unsafe trait IXamlCompositionBrushBase: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn FallbackColor(&self, value: *mut Color) -> HRESULT;
    unsafe fn SetFallbackColor(&self, value: Color) -> HRESULT;
}

/// What Synorama wants the background to look like.
#[derive(Clone, Copy)]
struct Look {
    solid: f64,
    colour: u32,
    blur: bool,
}

const USUAL: Look = Look { solid: 1.0, colour: NO_COLOUR, blur: false };

fn colour(rgb: u32, solid: f64) -> Color {
    Color { A: (solid * 255.0) as u8, R: (rgb >> 16) as u8, G: (rgb >> 8) as u8, B: rgb as u8 }
}

/// Takes over what Windows handed out.
unsafe fn own(object: *mut c_void) -> Result<IUnknown> {
    if object.is_null() {
        return Err(E_POINTER.into());
    }
    Ok(IUnknown::from_raw(object))
}

/// Made on the taskbar's thread. Nothing means: the brush Windows uses.
unsafe fn brush(look: Look) -> Result<Option<IUnknown>> {
    let mut made = std::ptr::null_mut();
    if look.blur {
        let factory: IAcrylicBrushFactory = RoGetActivationFactory(h!("Windows.UI.Xaml.Media.AcrylicBrush"))?;
        let mut inner = std::ptr::null_mut();
        factory.CreateInstance(std::ptr::null_mut(), &mut inner, &mut made).ok()?;
        let (made, _inner) = (own(made)?, own(inner));
        let tint = if look.colour == NO_COLOUR { 0x101014 } else { look.colour };
        let acrylic: IAcrylicBrush = made.cast()?;
        // What is behind the bar. The other source, 0, is refused to windows that are not in front.
        acrylic.SetBackgroundSource(1).ok()?;
        acrylic.SetTintColor(colour(tint, 1.0)).ok()?;
        acrylic.SetTintOpacity(look.solid).ok()?;
        // Otherwise Windows picks a milky layer of its own.
        let layer: IReference<f64> = PropertyValue::CreateDouble(look.solid)?.cast()?;
        made.cast::<IAcrylicBrush2>()?.SetTintLuminosityOpacity(layer.as_raw()).ok()?;
        // Shown when Windows has transparency effects turned off.
        made.cast::<IXamlCompositionBrushBase>()?.SetFallbackColor(colour(tint, look.solid.max(0.5))).ok()?;
        return Ok(Some(made));
    }
    if look.colour == NO_COLOUR {
        return Ok(None);
    }
    let factory: ISolidColorBrushFactory = RoGetActivationFactory(h!("Windows.UI.Xaml.Media.SolidColorBrush"))?;
    factory.CreateInstanceWithColor(colour(look.colour, 1.0), &mut made).ok()?;
    own(made).map(Some)
}

/// The rectangle that is filled, and how Windows filled it.
#[derive(Clone)]
struct Filled {
    shape: IShape,
    usual: Option<IUnknown>,
    changed: Arc<AtomicBool>,
}

/// Something painted behind the icons. Touched only on the taskbar's own thread.
#[derive(Clone)]
struct Piece {
    element: IUIElement,
    dispatcher: CoreDispatcher,
    /// How solid Windows made it.
    usual: f64,
    fill: Option<Filled>,
}
unsafe impl Send for Piece {}

impl Piece {
    /// Called on the taskbar's thread, while the piece is being added.
    unsafe fn new(layout: &IXamlDiagnostics, handle: Handle, filled: bool) -> Result<Piece> {
        let (mut object, mut dispatcher, mut usual) = (std::ptr::null_mut(), std::ptr::null_mut(), 1.0);
        layout.GetIInspectableFromHandle(handle, &mut object).ok()?;
        let object = own(object)?;
        let element: IUIElement = object.cast()?;
        element.Opacity(&mut usual).ok()?;
        object.cast::<IDependencyObject>()?.Dispatcher(&mut dispatcher).ok()?;
        let dispatcher = own(dispatcher)?.cast()?;
        let fill = if filled {
            let (shape, mut old) = (object.cast::<IShape>()?, std::ptr::null_mut());
            shape.Fill(&mut old).ok()?;
            Some(Filled { shape, usual: own(old).ok(), changed: Default::default() })
        } else {
            None
        };
        Ok(Piece { element, dispatcher, usual, fill })
    }

    unsafe fn paint(&self, look: Look) -> Result<()> {
        let mut solid = look.solid;
        if let Some(fill) = &self.fill {
            let new = brush(look)?;
            // Left alone for as long as only the strength matters.
            if new.is_some() || fill.changed.load(Relaxed) {
                fill.changed.store(new.is_some(), Relaxed);
                let brush = new.as_ref().or(fill.usual.as_ref());
                fill.shape.SetFill(brush.map_or(std::ptr::null_mut(), |b| b.as_raw())).ok()?;
            }
            if look.blur {
                // The brush itself knows how strong its colour is.
                solid = 1.0;
            }
        }
        self.element.SetOpacity(self.usual * solid).ok()
    }

    /// Takes effect when the taskbar's thread gets to it.
    fn send(&self, look: Look, state: &'static State) -> Result<()> {
        let piece = self.clone();
        let handler = DispatchedHandler::new(move || {
            let piece = &piece;
            if let Err(e) = unsafe { piece.paint(look) } {
                state.error.store(e.code().0 as u32, Relaxed);
            }
            Ok(())
        });
        self.dispatcher.RunAsync(CoreDispatcherPriority::Normal, &handler).map(|_| ())
    }
}

/// The taskbar backgrounds, everything in them, and the pieces that are painted.
#[derive(Default)]
struct Seen {
    inside: HashSet<Handle>,
    pieces: HashMap<Handle, Piece>,
}
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn signal() {
    unsafe {
        if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, CHANGED) {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
    }
}

/// Compares text from Windows without copying it.
unsafe fn is(text: Borrowed, wanted: PCWSTR) -> bool {
    !text.is_null() && PCWSTR(text).as_wide() == wanted.as_wide()
}

#[implement(IVisualTreeServiceCallback2)]
struct Watcher(IXamlDiagnostics);

impl IVisualTreeServiceCallback_Impl for Watcher_Impl {
    unsafe fn OnVisualTreeChange(&self, relation: Relation, element: Element, change: i32) -> HRESULT {
        let filled = is(element.name, w!("BackgroundFill"));
        let painted = filled || is(element.name, w!("BackgroundStroke"));
        let piece = if change == 0 && painted { Piece::new(&self.0, element.handle, filled).ok() } else { None };
        let Ok(mut lock) = SEEN.lock() else { return S_OK };
        let seen = lock.get_or_insert_with(Seen::default);
        if change == 0 {
            if is(element.kind, w!("Taskbar.TaskbarBackground")) || seen.inside.contains(&relation.parent) {
                seen.inside.insert(element.handle);
                if let Some(piece) = piece {
                    seen.pieces.insert(element.handle, piece);
                    signal();
                }
            }
        } else {
            seen.inside.remove(&element.handle);
            let old = seen.pieces.remove(&element.handle);
            // Letting go may make Windows call back here.
            drop(lock);
            drop(old);
        }
        S_OK
    }
}

impl IVisualTreeServiceCallback2_Impl for Watcher_Impl {
    unsafe fn OnElementStateChanged(&self, _: Handle, _: i32, _: PCWSTR) -> HRESULT {
        S_OK
    }
}

struct Sent<T>(T);
unsafe impl<T> Send for Sent<T> {}
impl<T> Sent<T> {
    fn take(self) -> T {
        self.0
    }
}

/// Sleeps until Synorama wants something else, a new taskbar appears, or Synorama is gone.
unsafe fn work(tree: IVisualTreeService, layout: IXamlDiagnostics) -> Option<()> {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let state = open_state()?;
    let changed = CreateEventW(None, false, false, CHANGED).ok()?;
    CreateEventW(None, true, true, READY).ok()?;
    let watcher: IVisualTreeServiceCallback2 = Watcher(layout).into();
    let hr = tree.AdviseVisualTreeChange(watcher.as_raw());
    state.error.store(hr.0 as u32, Relaxed);
    let mut alive: Option<HANDLE> = None;
    loop {
        if alive.is_none() {
            alive = OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0001), false, ALIVE).ok();
        }
        let look = if alive.is_some() {
            Look { solid: state.solid.load(Relaxed).min(100) as f64 / 100.0, colour: state.colour.load(Relaxed), blur: state.blur.load(Relaxed) == 1 }
        } else {
            USUAL
        };
        let pieces: Vec<Piece> = SEEN.lock().ok().and_then(|s| s.as_ref().map(|s| s.pieces.values().cloned().collect())).unwrap_or_default();
        state.found.store(pieces.len() as u32, Relaxed);
        state.error.store(0, Relaxed);
        for piece in pieces {
            if let Err(e) = piece.send(look, state) {
                state.error.store(e.code().0 as u32, Relaxed);
            }
        }
        let gone = match alive {
            Some(mutex) => WaitForMultipleObjects(&[changed, mutex], false, INFINITE) != WAIT_OBJECT_0,
            None => WaitForSingleObject(changed, INFINITE) != WAIT_OBJECT_0,
        };
        if gone {
            let mutex = alive.take()?;
            let _ = ReleaseMutex(mutex);
            let _ = CloseHandle(mutex);
        }
    }
}

#[implement(IObjectWithSite)]
struct Helper;

impl IObjectWithSite_Impl for Helper_Impl {
    fn SetSite(&self, site: Ref<IUnknown>) -> Result<()> {
        static ONCE: std::sync::Once = std::sync::Once::new();
        if let Some(site) = site.as_ref() {
            let site = Sent((site.cast::<IVisualTreeService>()?, site.cast::<IXamlDiagnostics>()?));
            // Asking for the layout from this thread can make Explorer wait for itself.
            ONCE.call_once(|| {
                let _ = std::thread::Builder::new().spawn(move || unsafe {
                    let (tree, layout) = site.take();
                    work(tree, layout)
                });
            });
        }
        Ok(())
    }

    fn GetSite(&self, _: *const GUID, _: *mut *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let helper: IObjectWithSite = Helper.into();
        unsafe { helper.query(iid, object).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

#[no_mangle]
unsafe extern "system" fn DllGetClassObject(class: *const GUID, iid: *const GUID, object: *mut *mut c_void) -> HRESULT {
    if class.is_null() || *class != CLASS {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    // The thread lives here, so the file must stay.
    let mut module = HMODULE::default();
    let _ = GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, PCWSTR(DllGetClassObject as *const u16), &mut module);
    let factory: IClassFactory = Factory.into();
    factory.query(iid, object)
}

#[no_mangle]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
