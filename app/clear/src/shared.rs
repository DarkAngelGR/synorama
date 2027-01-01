// What Notch and its helper inside Explorer share. Included by both.
// The number at the end changes whenever their agreement does, because an old helper stays
// in Explorer until the next sign-in.
pub const STATE: PCWSTR = w!("Local\\NotchClearState3");
pub const CHANGED: PCWSTR = w!("Local\\NotchClearChanged3");
/// Exists once the helper is in place.
pub const READY: PCWSTR = w!("Local\\NotchClearReady3");
/// Held by Notch for as long as it runs. Windows lets go of it even after a crash.
pub const ALIVE: PCWSTR = w!("Local\\NotchClearAlive3");
pub const CLASS: GUID = GUID::from_u128(0x6f0c1c52_6a0e_4b0b_9a53_6e1f7c2b8d41);

/// The shared memory.
#[repr(C)]
pub struct State {
    /// How solid the background is, 0 to 100.
    pub solid: AtomicU32,
    /// Background pieces found, and the last thing that went wrong.
    pub found: AtomicU32,
    pub error: AtomicU32,
}

pub fn open_state() -> Option<&'static State> {
    unsafe {
        let map = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, size_of::<State>() as u32, STATE).ok()?;
        // Kept until the program ends.
        (MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, size_of::<State>()).Value as *const State).as_ref()
    }
}
