//! Steam's current networking (ISteamNetworkingSockets, "SteamNetworkingSockets013"), reached
//! through the game's own old steam_api.dll: that DLL has no wrappers for it, but its
//! ISteamClient::GetISteamGenericInterface hands out any interface the installed Steam client has.
//!
//! Unlike the old ISteamNetworking sockets the game uses, a P2P connection made here can always
//! fall back to Valve's relay network (Steam Datagram Relay): both PCs only make outgoing
//! connections, so neither player's router has to let the other one in.
//!
//! Layouts and method order are from the Steamworks SDK 1.65 headers, 32-bit Windows (pack 8);
//! `layout-check/layout.cpp` checks them with the real headers.

use core::ffi::{c_char, c_void};

pub const SOCKETS_VERSION: &[u8] = b"SteamNetworkingSockets013\0";
pub const UTILS_VERSION: &[u8] = b"SteamNetworkingUtils004\0";
const CLIENT_VERSION: &[u8] = b"SteamClient017\0";

/// ESteamNetworkingConnectionState.
pub const ST_NONE: i32 = 0;
pub const ST_CONNECTING: i32 = 1;
pub const ST_FINDING_ROUTE: i32 = 2;
pub const ST_CONNECTED: i32 = 3;
pub const ST_CLOSED_BY_PEER: i32 = 4;
pub const ST_PROBLEM: i32 = 5;

pub fn conn_state_label(s: i32) -> &'static str {
    match s {
        ST_NONE => "none",
        ST_CONNECTING => "connecting",
        ST_FINDING_ROUTE => "finding a route",
        ST_CONNECTED => "connected",
        ST_CLOSED_BY_PEER => "closed by the other side",
        ST_PROBLEM => "failed",
        _ => "?",
    }
}

/// ESteamNetworkingAvailability of the relay network.
pub fn availability_label(a: i32) -> &'static str {
    match a {
        -102 => "cannot try",
        -101 => "failed",
        -100 => "previously failed",
        -10 => "retrying",
        1 => "not started",
        2 => "waiting",
        3 => "starting",
        100 => "ready",
        _ => "unknown",
    }
}

const IDENTITY_STEAMID: i32 = 16;
const SEND_NO_NAGLE: i32 = 1;
const SEND_RELIABLE: i32 = 8;
const INFO_FLAG_RELAYED: i32 = 16;

/// ESteamNetworkingConfigValue / DataType.
const CFG_TIMEOUT_INITIAL: i32 = 24;
const CFG_ICE_ENABLE: i32 = 104;
const CFG_TYPE_INT32: i32 = 1;

/// SteamNetworkingIdentity (136 bytes, pack 1).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Identity {
    kind: i32,
    size: i32,
    /// First 8 bytes of a 128-byte union: the SteamID as two halves (the struct has no alignment).
    id: [u32; 2],
    rest: [u32; 30],
}

impl Identity {
    pub fn steam(id: u64) -> Identity {
        Identity { kind: IDENTITY_STEAMID, size: 8, id: [id as u32, (id >> 32) as u32], rest: [0; 30] }
    }
    /// The SteamID, or 0 for any other kind of identity.
    pub fn steam_id(&self) -> u64 {
        if self.kind == IDENTITY_STEAMID {
            (self.id[1] as u64) << 32 | self.id[0] as u64
        } else {
            0
        }
    }
}

/// SteamNetConnectionInfo_t (696 bytes).
#[repr(C)]
pub struct ConnInfo {
    pub remote: Identity,
    pub user_data: i64,
    pub listen: u32,
    addr: [u16; 9],
    pad1: u16,
    pub pop_remote: u32,
    pub pop_relay: u32,
    pub state: i32,
    pub end_reason: i32,
    end_debug: [u8; 128],
    description: [u8; 128],
    pub flags: i32,
    reserved: [u32; 63],
}

impl ConnInfo {
    pub fn zeroed() -> ConnInfo {
        unsafe { core::mem::zeroed() }
    }
    pub fn relayed(&self) -> bool {
        self.flags & INFO_FLAG_RELAYED != 0
    }
    pub fn end_debug(&self) -> String {
        let n = self.end_debug.iter().position(|&b| b == 0).unwrap_or(self.end_debug.len());
        String::from_utf8_lossy(&self.end_debug[..n]).into_owned()
    }
    /// The relay's data centre as Steam's 3 or 4 letter code ("syd"), empty if there is none.
    pub fn relay_code(&self) -> String {
        let p = self.pop_relay;
        [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8].iter().filter(|b| b.is_ascii_alphanumeric()).map(|&b| b as char).collect()
    }
}

/// SteamNetConnectionStatusChangedCallback_t (id 1221, 712 bytes).
#[repr(C)]
pub struct StatusChanged {
    pub conn: u32,
    pub info: ConnInfo,
    pub old_state: i32,
}
pub const STATUS_CHANGED_ID: i32 = 1221;

/// SteamNetworkingMessage_t, up to the fields used here.
#[repr(C)]
struct Message {
    data: *const u8,
    size: i32,
    conn: u32,
    peer: Identity,
    conn_user_data: i64,
    received_us: i64,
    number: i64,
    free_data: *const c_void,
    release: Option<unsafe extern "C" fn(*mut Message)>,
}

/// SteamNetworkingConfigValue_t (16 bytes).
#[repr(C)]
struct ConfigValue {
    value: i32,
    data_type: i32,
    int32: i32,
    pad: i32,
}

/// The two interfaces. The pointers belong to Steam and stay valid until SteamAPI_Shutdown.
#[derive(Clone, Copy)]
pub struct Sockets {
    sockets: *mut c_void,
    utils: *mut c_void,
}
// Steam's interfaces may be called from any thread.
unsafe impl Send for Sockets {}
unsafe impl Sync for Sockets {}

unsafe fn method(obj: *mut c_void, slot: usize) -> usize {
    *(*(obj as *const *const usize)).add(slot)
}

/// Full x87 precision while Steam's code runs, the caller's setting back afterwards.
///
/// Direct3D 9 puts the thread that creates its device (the game's main thread) in single precision.
/// Steam's networking library computes its clock on the x87: rounded to 24 bits it runs backwards,
/// the library's `Assert( usecElapsed >= 0 )` fails, and Steam writes a crash dump holding the
/// network lock: the game stood still for 4 to 7 s in every join (measured, 22 Dec 2026).
pub struct FullPrecision(u16);

pub fn x87_control() -> u16 {
    let mut cw = 0u16;
    unsafe { core::arch::asm!("fnstcw word ptr [{}]", in(reg) &mut cw, options(nostack)) };
    cw
}
fn set_x87_control(cw: u16) {
    unsafe { core::arch::asm!("fldcw word ptr [{}]", in(reg) &cw, options(nostack, readonly)) };
}
impl FullPrecision {
    pub fn new() -> FullPrecision {
        let cw = x87_control();
        // Bits 8-9: 0 single, 2 double (what a Windows thread starts with), 3 extended.
        set_x87_control(cw & !0x300 | 0x200);
        FullPrecision(cw)
    }
}
impl Drop for FullPrecision {
    fn drop(&mut self) {
        set_x87_control(self.0);
    }
}

/// Told about every Steam call that took 100 ms or more.
pub static SLOW_CALL: std::sync::OnceLock<fn(&str, u128)> = std::sync::OnceLock::new();

macro_rules! call {
    ($obj:expr, $slot:expr, ($($t:ty),*) -> $r:ty, $($a:expr),*) => {{
        let f: unsafe extern "thiscall" fn(*mut c_void, $($t),*) -> $r = core::mem::transmute(method($obj, $slot));
        let _precision = FullPrecision::new();
        let t = std::time::Instant::now();
        let r = f($obj, $($a),*);
        let ms = t.elapsed().as_millis();
        if ms >= 100 {
            if let Some(tell) = SLOW_CALL.get() {
                tell(stringify!($slot), ms);
            }
        }
        r
    }};
}

// Method slots in the 013 header order.
const S_CREATE_LISTEN_P2P: usize = 2;
const S_CONNECT_P2P: usize = 3;
const S_ACCEPT: usize = 4;
const S_CLOSE_CONNECTION: usize = 5;
const S_CLOSE_LISTEN: usize = 6;
const S_SEND: usize = 11;
const S_RECEIVE: usize = 14;
const S_INFO: usize = 15;
const S_REAL_TIME: usize = 16;
const S_INIT_AUTH: usize = 22;
const S_AUTH_STATUS: usize = 23;
const U_RELAY_STATUS: usize = 1;
const U_CHECK_PING_DATA: usize = 7;

impl Sockets {
    /// Asks the running Steam client for the interfaces. `export` finds steam_api.dll exports.
    /// Steam must be initialised by the caller (the game does it).
    pub unsafe fn open(export: impl Fn(&[u8]) -> *mut c_void) -> Result<Sockets, String> {
        let get = |name: &[u8]| {
            let p = export(name);
            if p.is_null() {
                Err(format!("steam_api.dll has no {}", String::from_utf8_lossy(&name[..name.len() - 1])))
            } else {
                Ok(p)
            }
        };
        let create: unsafe extern "C" fn(*const u8) -> *mut c_void = core::mem::transmute(get(b"SteamInternal_CreateInterface\0")?);
        let pipe: unsafe extern "C" fn() -> i32 = core::mem::transmute(get(b"SteamAPI_GetHSteamPipe\0")?);
        let user: unsafe extern "C" fn() -> i32 = core::mem::transmute(get(b"SteamAPI_GetHSteamUser\0")?);
        let generic: unsafe extern "C" fn(*mut c_void, i32, i32, *const u8) -> *mut c_void =
            core::mem::transmute(get(b"SteamAPI_ISteamClient_GetISteamGenericInterface\0")?);
        get(b"SteamAPI_RegisterCallback\0")?; // used by on_status_changed
        let client = create(CLIENT_VERSION.as_ptr());
        let (u, p) = (user(), pipe());
        if client.is_null() || p == 0 {
            return Err("Steam is not initialised".into());
        }
        let sockets = generic(client, u, p, SOCKETS_VERSION.as_ptr());
        // Utils belongs to no user (the SDK asks with user 0).
        let utils = generic(client, 0, p, UTILS_VERSION.as_ptr());
        if sockets.is_null() || utils.is_null() {
            return Err("this Steam client does not offer SteamNetworkingSockets013".into());
        }
        Ok(Sockets { sockets, utils })
    }

    /// Starts measuring the relay network (the SDK's InitRelayNetworkAccess), so that the first
    /// connection does not have to wait for it.
    pub unsafe fn init_relay(&self) {
        call!(self.utils, U_CHECK_PING_DATA, (f32) -> u8, 1e10f32);
    }

    pub unsafe fn relay_status(&self) -> i32 {
        call!(self.utils, U_RELAY_STATUS, (*mut c_void) -> i32, core::ptr::null_mut())
    }

    /// Fetches this account's network certificate for the game early (joins need one); returns the
    /// same availability numbers as relay_status.
    pub unsafe fn init_auth(&self) -> i32 {
        call!(self.sockets, S_INIT_AUTH, () -> i32,)
    }

    #[allow(dead_code)] // examples/relay_check.rs
    pub unsafe fn auth_status(&self) -> i32 {
        call!(self.sockets, S_AUTH_STATUS, (*mut c_void) -> i32, core::ptr::null_mut())
    }

    unsafe fn options(timeout_s: u32, relay_only: bool) -> ([ConfigValue; 2], i32) {
        let o = [
            ConfigValue { value: CFG_TIMEOUT_INITIAL, data_type: CFG_TYPE_INT32, int32: timeout_s as i32 * 1000, pad: 0 },
            // 0 = no direct (ICE) routes at all.
            ConfigValue { value: CFG_ICE_ENABLE, data_type: CFG_TYPE_INT32, int32: 0, pad: 0 },
        ];
        (o, if relay_only { 2 } else { 1 })
    }

    pub unsafe fn listen(&self, vport: i32, timeout_s: u32, relay_only: bool) -> u32 {
        let (o, n) = Self::options(timeout_s, relay_only);
        call!(self.sockets, S_CREATE_LISTEN_P2P, (i32, i32, *const ConfigValue) -> u32, vport, n, o.as_ptr())
    }

    pub unsafe fn connect(&self, steam_id: u64, vport: i32, timeout_s: u32, relay_only: bool) -> u32 {
        let (o, n) = Self::options(timeout_s, relay_only);
        let who = Identity::steam(steam_id);
        call!(self.sockets, S_CONNECT_P2P, (*const Identity, i32, i32, *const ConfigValue) -> u32, &who, vport, n, o.as_ptr())
    }

    /// EResult: 1 is OK.
    pub unsafe fn accept(&self, conn: u32) -> i32 {
        call!(self.sockets, S_ACCEPT, (u32) -> i32, conn)
    }

    /// `linger`: messages already sent are still delivered before the connection goes.
    pub unsafe fn close(&self, conn: u32, linger: bool) {
        call!(self.sockets, S_CLOSE_CONNECTION, (u32, i32, *const c_char, u32) -> u8, conn, 1000, core::ptr::null(), linger as u32);
    }

    pub unsafe fn close_listen(&self, listen: u32) {
        call!(self.sockets, S_CLOSE_LISTEN, (u32) -> u8, listen);
    }

    pub unsafe fn send(&self, conn: u32, data: *const u8, len: u32, reliable: bool) -> bool {
        let flags = SEND_NO_NAGLE | if reliable { SEND_RELIABLE } else { 0 };
        call!(self.sockets, S_SEND, (u32, *const u8, u32, i32, *mut i64) -> i32, conn, data, len, flags, core::ptr::null_mut()) == 1
    }

    /// The next whole message, copied out.
    pub unsafe fn receive(&self, conn: u32) -> Option<Vec<u8>> {
        let mut m: *mut Message = core::ptr::null_mut();
        let n = call!(self.sockets, S_RECEIVE, (u32, *mut *mut Message, i32) -> i32, conn, &mut m, 1);
        if n < 1 || m.is_null() {
            return None;
        }
        let len = (*m).size.max(0) as usize;
        let v = if len == 0 || (*m).data.is_null() { Vec::new() } else { core::slice::from_raw_parts((*m).data, len).to_vec() };
        if let Some(release) = (*m).release {
            let _precision = FullPrecision::new();
            release(m);
        }
        Some(v)
    }

    pub unsafe fn info(&self, conn: u32) -> Option<ConnInfo> {
        let mut i = ConnInfo::zeroed();
        let ok = call!(self.sockets, S_INFO, (u32, *mut ConnInfo) -> u8, conn, &mut i);
        (ok != 0).then_some(i)
    }

    /// Round trip in milliseconds.
    pub unsafe fn ping(&self, conn: u32) -> Option<i32> {
        // SteamNetConnectionRealTimeStatus_t: state, ping, ... (120 bytes; room to spare).
        let mut st = [0i32; 64];
        let r = call!(self.sockets, S_REAL_TIME, (u32, *mut i32, i32, *mut c_void) -> i32, conn, st.as_mut_ptr(), 0, core::ptr::null_mut());
        (r == 1 && st[1] >= 0).then_some(st[1])
    }
}

// ---- the status callback -------------------------------------------------------------------------

/// The shape steam_api.dll expects of a registered callback (CCallbackBase): a vtable of Run (with
/// call result), Run and GetCallbackSizeBytes, then flags and the callback id.
#[repr(C)]
struct CallbackBase {
    vtable: *const [usize; 3],
    flags: u8,
    id: i32,
    f: unsafe fn(&StatusChanged),
}

unsafe extern "thiscall" fn cb_run_result(this: *mut CallbackBase, param: *const StatusChanged, _io_failure: u32, _call: u64) {
    ((*this).f)(&*param);
}
unsafe extern "thiscall" fn cb_run(this: *mut CallbackBase, param: *const StatusChanged) {
    ((*this).f)(&*param);
}
unsafe extern "thiscall" fn cb_size(_this: *mut CallbackBase) -> i32 {
    core::mem::size_of::<StatusChanged>() as i32
}

/// Calls `f` (from inside SteamAPI_RunCallbacks) for every connection state change. Registered
/// for the life of the process.
pub unsafe fn on_status_changed(register: *mut c_void, f: unsafe fn(&StatusChanged)) {
    let vtable: &'static [usize; 3] = Box::leak(Box::new([cb_run_result as *const () as usize, cb_run as *const () as usize, cb_size as *const () as usize]));
    let cb = Box::leak(Box::new(CallbackBase { vtable, flags: 0, id: STATUS_CHANGED_ID, f }));
    let register: unsafe extern "C" fn(*mut CallbackBase, i32) = core::mem::transmute(register);
    register(cb, STATUS_CHANGED_ID);
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    #[test]
    fn layouts() {
        assert_eq!(size_of::<Identity>(), 136);
        assert_eq!(size_of::<ConnInfo>(), 696);
        assert_eq!(offset_of!(ConnInfo, listen), 144);
        assert_eq!(offset_of!(ConnInfo, pop_relay), 172);
        assert_eq!(offset_of!(ConnInfo, state), 176);
        assert_eq!(offset_of!(ConnInfo, end_debug), 184);
        assert_eq!(offset_of!(ConnInfo, flags), 440);
        assert_eq!(size_of::<StatusChanged>(), 712);
        assert_eq!(offset_of!(StatusChanged, info), 8);
        assert_eq!(offset_of!(Message, conn_user_data), 152);
        assert_eq!(offset_of!(Message, release), 180);
        assert_eq!(size_of::<ConfigValue>(), 16);
    }

    #[test]
    fn full_precision_and_back() {
        let was = x87_control();
        set_x87_control(was & !0x300); // as Direct3D 9 leaves the main thread
        {
            let _p = FullPrecision::new();
            assert_eq!(x87_control() & 0x300, 0x200);
        }
        assert_eq!(x87_control() & 0x300, 0);
        set_x87_control(was);
    }

    #[test]
    fn identity_round_trip() {
        assert_eq!(Identity::steam(76561198000001234).steam_id(), 76561198000001234);
    }

    #[test]
    fn relay_code_letters() {
        let mut i = ConnInfo::zeroed();
        assert_eq!(i.relay_code(), "");
        i.pop_relay = u32::from_be_bytes([0, b's', b'y', b'd']);
        assert_eq!(i.relay_code(), "syd");
    }
}
