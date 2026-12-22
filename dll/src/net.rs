//! Multiplayer connection: optional patches to how the game opens its join sockets, and a log of
//! what a join is doing. EXPERIMENTAL.
//!
//! The game joins a host over the old Steam ISteamNetworking socket API: a Steam peer-to-peer
//! socket and a direct-IP socket side by side, each with a 10 s timeout, inside a 15 s join window,
//! and with Steam's relay turned off. When neither connects it only says "No response from host":
//! the socket state and the P2P session error are thrown away. The log keeps them.
//!
//! Patches (each off by default, the defaults being the game's own values):
//! - relay_join: the relay argument of the game's CreateP2PConnectionSocket wrapper becomes true.
//! - relay_host: the relay argument of the host's CreateListenSocket calls becomes true.
//! - join_window_seconds, socket_timeout_seconds: the immediates the game uses.
//!
//! Every patched byte is compared with the expected original first. If any site of a setting
//! differs (another game version), none of that setting's bytes are written and the log says why.
//!
//! Addresses are for Napoleon.exe 2023-05-12 (PE timestamp 1683919231), image base 0x400000; they
//! are kept as RVAs and rebased on the real module base (the exe is relocatable). Found by
//! decompiling the exe (Kuna).

use crate::config::{NetConfig, JOIN_WINDOW_DEFAULT, SOCKET_TIMEOUT_DEFAULT};
use crate::ffi::{GetModuleHandleW, GetProcAddress, VirtualProtect, BOOL, HMODULE};
use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

#[link(name = "kernel32")]
extern "system" {
    fn FlushInstructionCache(process: isize, addr: *const c_void, size: usize) -> BOOL;
    fn GetCurrentProcess() -> isize;
    fn VirtualAlloc(addr: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
    fn GetTickCount() -> u32;
    fn QueryPerformanceCounter(count: *mut i64) -> BOOL;
    fn QueryPerformanceFrequency(freq: *mut i64) -> BOOL;
}

const IMAGE_BASE: usize = 0x40_0000;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;

pub const fn rva(va: usize) -> usize {
    va - IMAGE_BASE
}

// ---- patch sites ---------------------------------------------------------------------------------

/// Game wrapper for CreateP2PConnectionSocket(steamID, vport, timeout, relay) at 0xff8f30:
/// `PUSH dword [ESP+0x1c]` pushes the relay argument. Used by the joiner's P2P socket and the
/// host's loopback socket.
const RELAY_JOIN_SITE: usize = rva(0xFF_8F42);
const RELAY_JOIN_OLD: [u8; 4] = [0xFF, 0x74, 0x24, 0x1C];
const RELAY_JOIN_NEW: [u8; 4] = [0x6A, 0x01, 0x90, 0x90]; // PUSH 1; NOP; NOP

/// `PUSH 0` relay argument: CreateListenSocket when hosting (sub_4477b0), the same call when the
/// listen socket is re-created (sub_447c00), and the host's own loopback P2P socket.
const RELAY_HOST_SITES: [usize; 3] = [rva(0x44_7819), rva(0x44_7C1A), rva(0x44_7848)];
const RELAY_HOST_OLD: [u8; 2] = [0x6A, 0x00];
const RELAY_HOST_NEW: [u8; 2] = [0x6A, 0x01];

/// sub_4c0c70, lobby entered: `MOV dword [EBP+0x30], 15000` starts the join window (ms).
const JOIN_WINDOW_SITE: usize = rva(0x4C_0E9F);
const JOIN_WINDOW_OLD: [u8; 7] = [0xC7, 0x45, 0x30, 0x98, 0x3A, 0x00, 0x00];

/// sub_447df0: `PUSH 10` timeout seconds for CreateP2PConnectionSocket and CreateConnectionSocket.
const SOCKET_TIMEOUT_SITES: [usize; 2] = [rva(0x44_7F4D), rva(0x44_7FAD)];
const SOCKET_TIMEOUT_OLD: [u8; 2] = [0x6A, 0x0A];

/// The join window instruction with a new value in milliseconds.
pub fn join_window_bytes(seconds: u32) -> [u8; 7] {
    let ms = (seconds * 1000).to_le_bytes();
    [0xC7, 0x45, 0x30, ms[0], ms[1], ms[2], ms[3]]
}

/// `PUSH imm8` with the timeout in seconds (1..=120 fits a positive imm8).
pub fn socket_timeout_bytes(seconds: u32) -> [u8; 2] {
    [0x6A, seconds.min(127) as u8]
}

unsafe fn bytes_at(addr: usize, n: usize) -> &'static [u8] {
    core::slice::from_raw_parts(addr as *const u8, n)
}

/// Writes code bytes: unprotect, copy, restore, flush.
unsafe fn write_code(addr: usize, bytes: &[u8]) -> bool {
    let mut old = 0u32;
    if VirtualProtect(addr as *mut c_void, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
        return false;
    }
    core::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
    let mut tmp = 0u32;
    VirtualProtect(addr as *mut c_void, bytes.len(), old, &mut tmp);
    FlushInstructionCache(GetCurrentProcess(), addr as *const c_void, bytes.len());
    true
}

/// One setting's patch: every (rva, old, new) is checked first; all are written or none.
unsafe fn apply(base: usize, name: &str, what: &str, sites: &[(usize, &[u8], &[u8])]) {
    for (r, old, _) in sites {
        let have = bytes_at(base + r, old.len());
        if have != *old {
            crate::log!(
                "network: {name} NOT applied: bytes at {:#x} are {have:02x?}, expected {old:02x?} (different game version?)",
                IMAGE_BASE + r
            );
            return;
        }
    }
    for (r, _, new) in sites {
        if !write_code(base + r, new) {
            // VirtualProtect on the exe's own code does not fail in practice; if the first write
            // failed nothing was written, a later failure is reported as partial.
            crate::log!("network: {name}: VirtualProtect failed at {:#x}: setting may be partly applied", IMAGE_BASE + r);
            return;
        }
    }
    crate::log!("network: {name}: {what}");
}

unsafe fn apply_patches(base: usize, n: &NetConfig) {
    if n.relay_join {
        apply(base, "relay_join", "applied (the join's Steam P2P socket may use Steam's relay)", &[(RELAY_JOIN_SITE, &RELAY_JOIN_OLD[..], &RELAY_JOIN_NEW[..])]);
    }
    if n.relay_host {
        let s: Vec<(usize, &[u8], &[u8])> = RELAY_HOST_SITES.iter().map(|&r| (r, &RELAY_HOST_OLD[..], &RELAY_HOST_NEW[..])).collect();
        apply(base, "relay_host", "applied (the hosted game's listen socket may use Steam's relay)", &s);
    }
    if n.join_window_seconds != JOIN_WINDOW_DEFAULT {
        let new = join_window_bytes(n.join_window_seconds);
        let what = format!("applied ({} s instead of {JOIN_WINDOW_DEFAULT} s)", n.join_window_seconds);
        apply(base, "join_window_seconds", &what, &[(JOIN_WINDOW_SITE, &JOIN_WINDOW_OLD[..], &new[..])]);
    }
    if n.socket_timeout_seconds != SOCKET_TIMEOUT_DEFAULT {
        let new = socket_timeout_bytes(n.socket_timeout_seconds);
        let s: Vec<(usize, &[u8], &[u8])> = SOCKET_TIMEOUT_SITES.iter().map(|&r| (r, &SOCKET_TIMEOUT_OLD[..], &new[..])).collect();
        let what = format!("applied ({} s instead of {SOCKET_TIMEOUT_DEFAULT} s)", n.socket_timeout_seconds);
        apply(base, "socket_timeout_seconds", &what, &s);
    }
}

// ---- log: privacy helpers and labels -------------------------------------------------------------

/// A SteamID as its last 4 decimal digits only.
pub fn mask_steamid(id: u64) -> String {
    if id == 0 {
        return "none".into();
    }
    format!("\u{2026}{:04}", id % 10_000)
}

/// An IPv4 address (Steam API host order: first octet in the high byte) as a.b.x.x.
pub fn mask_ip(ip: u32) -> String {
    if ip == 0 {
        return "none".into();
    }
    format!("{}.{}.x.x", ip >> 24, (ip >> 16) & 0xFF)
}

/// ESNetSocketState.
pub fn socket_state_label(s: i32) -> &'static str {
    match s {
        -1 => "GetSocketInfo failed",
        0 => "invalid",
        1 => "connected",
        10 => "started",
        11 => "own addresses found",
        12 => "got the other side's addresses",
        15 => "challenge handshake",
        21 => "disconnecting",
        22 => "local disconnect",
        23 => "timeout during connect",
        24 => "remote end disconnected",
        25 => "connection broken",
        _ => "?",
    }
}

/// ESNetSocketConnectionType.
pub fn connection_type_label(t: i32) -> &'static str {
    match t {
        0 => "not connected",
        1 => "UDP direct",
        2 => "UDP relay",
        _ => "?",
    }
}

/// EP2PSessionError.
pub fn p2p_error_label(e: u8) -> &'static str {
    match e {
        0 => "none",
        1 => "target not running the game",
        2 => "no rights (not friends / does not own the game)",
        3 => "target not logged into Steam",
        4 => "timeout",
        _ => "?",
    }
}

/// The game's net state dword. Writers: 0 in several reset paths; 2 when the join opens its
/// sockets (0x447f83); 3 when a joining client's socket connects (0x449ae9) and when the host
/// opens a lobby's listen socket (0x447d72); 4 during the game's self-test when multiplayer starts
/// (0x447860: it listens and connects to its own SteamID, then closes both). Nothing writes 1.
pub fn net_state_label(s: u32) -> &'static str {
    match s {
        0 => "idle / reset",
        2 => "connecting",
        3 => "in a game or hosting",
        4 => "self-test",
        _ => "?",
    }
}

/// Socket states after which Steam will not connect this socket any more.
fn is_terminal(s: i32) -> bool {
    (21..=25).contains(&s) || s == 0
}

// ---- game memory the log reads -------------------------------------------------------------------

/// The game's net state (VA 0x14964a0) and client socket handles (0x146ddf0 P2P, 0x146ddf4
/// direct IP), each checked against an instruction in sub_447df0 that writes it.
const NET_STATE_RVA: usize = rva(0x149_64A0);
const SOCK_P2P_RVA: usize = rva(0x146_DDF0);
const SOCK_IP_RVA: usize = rva(0x146_DDF4);
/// `MOV dword [net state], 2` at 0x447f83.
const NET_STATE_WRITE: usize = rva(0x44_7F83);
/// `MOV [P2P handle], EAX` at 0x447fbf and `MOV [IP handle], EAX` at 0x447fd6.
const SOCK_P2P_WRITE: usize = rva(0x44_7FBF);
const SOCK_IP_WRITE: usize = rva(0x44_7FD6);

/// The game reaches ISteamNetworking as `PUSH ctx; CALL [SteamInternal_ContextInit]; ADD ESP,4;
/// MOV ECX,[EAX+0x20]` (wrapper 0xff8f30, instructions from 0xff8f31). The log does the same.
const SELF_CODE: usize = rva(0xFF_8F31);
const STEAM_CONTEXT_RVA: usize = rva(0x146_3170);
const NETWORKING_FIELD: usize = 0x20;

/// Wrapper call sites the log redirects to see their arguments (each a 5-byte CALL rel32).
/// CreateConnectionSocket(ip, port, timeout) from the join (sub_447df0), wrapper 0xff8ed0.
const CONNECT_CALL: usize = rva(0x44_7FC9);
const CONNECT_WRAPPER: usize = rva(0xFF_8ED0);
/// CreateP2PConnectionSocket(steamID, vport, timeout, relay) from the join, wrapper 0xff8f30.
const P2P_CALL: usize = rva(0x44_7FA8);
const P2P_WRAPPER: usize = rva(0xFF_8F30);
/// CreateListenSocket(vport, ip, port, relay) in the self-test (sub_4477b0) and when a lobby is
/// opened (sub_447c00), wrapper 0xff8f00.
const SELF_TEST_LISTEN_CALL: usize = rva(0x44_7825);
const LOBBY_LISTEN_CALL: usize = rva(0x44_7C26);
const LISTEN_WRAPPER: usize = rva(0xFF_8F00);

/// The log's own sites were all found, so poll() may run.
static LOG_READY: AtomicBool = AtomicBool::new(false);
static NET_STATE: AtomicUsize = AtomicUsize::new(0);
static SOCK_ADDR: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static CONTEXT_INIT_SLOT: AtomicUsize = AtomicUsize::new(0);
static STEAM_CONTEXT: AtomicUsize = AtomicUsize::new(0);
static O_RUN_CALLBACKS: AtomicUsize = AtomicUsize::new(0);
static O_CONNECT: AtomicUsize = AtomicUsize::new(0);
static O_LISTEN: AtomicUsize = AtomicUsize::new(0);
static O_P2P: AtomicUsize = AtomicUsize::new(0);
/// The join in progress is a route test: the game's own two sockets are not opened.
static SKIP_SOCKETS: AtomicBool = AtomicBool::new(false);

type GetSocketInfoFn = unsafe extern "C" fn(*mut c_void, u32, *mut u64, *mut i32, *mut u32, *mut u16) -> u8;
type GetSocketConnectionTypeFn = unsafe extern "C" fn(*mut c_void, u32) -> i32;
type GetP2PSessionStateFn = unsafe extern "C" fn(*mut c_void, u64, *mut P2PSessionState) -> u8;
static F_SOCKET_INFO: AtomicUsize = AtomicUsize::new(0);
static F_CONNECTION_TYPE: AtomicUsize = AtomicUsize::new(0);
static F_SESSION_STATE: AtomicUsize = AtomicUsize::new(0);

/// P2PSessionState_t (steam_api 1.42, 20 bytes; same layout with pack 4 or 8).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct P2PSessionState {
    pub connection_active: u8,
    pub connecting: u8,
    pub session_error: u8,
    pub using_relay: u8,
    pub bytes_queued: i32,
    pub packets_queued: i32,
    pub remote_ip: u32,
    pub remote_port: u16,
}

unsafe fn rd32(addr: usize) -> u32 {
    core::ptr::read_unaligned(addr as *const u32)
}

/// Checks the instructions that tell where the net state, handles and Steam context are.
unsafe fn check_log_sites(base: usize, exe: HMODULE) -> Result<(), String> {
    let ns = base + NET_STATE_RVA;
    let b = bytes_at(base + NET_STATE_WRITE, 10);
    if !(b[0] == 0xC7 && b[1] == 0x05 && rd32(base + NET_STATE_WRITE + 2) as usize == ns && b[6..] == [2, 0, 0, 0]) {
        return Err(format!("net state write at {:#x} is {b:02x?}", IMAGE_BASE + NET_STATE_WRITE));
    }
    for (site, target) in [(SOCK_P2P_WRITE, SOCK_P2P_RVA), (SOCK_IP_WRITE, SOCK_IP_RVA)] {
        let b = bytes_at(base + site, 5);
        if !(b[0] == 0xA3 && rd32(base + site + 1) as usize == base + target) {
            return Err(format!("socket handle write at {:#x} is {b:02x?}", IMAGE_BASE + site));
        }
    }
    let slot = crate::iat::slot_addr(exe, "steam_api.dll", "SteamInternal_ContextInit")
        .ok_or("steam_api.dll!SteamInternal_ContextInit not imported")?;
    let ctx = base + STEAM_CONTEXT_RVA;
    let b = bytes_at(base + SELF_CODE, 17);
    let ok = b[0] == 0x68
        && rd32(base + SELF_CODE + 1) as usize == ctx
        && b[5] == 0xFF
        && b[6] == 0x15
        && rd32(base + SELF_CODE + 7) as usize == slot
        && b[11..] == [0x83, 0xC4, 0x04, 0x8B, 0x48, NETWORKING_FIELD as u8];
    if !ok {
        return Err(format!("ISteamNetworking access at {:#x} is {b:02x?}", IMAGE_BASE + SELF_CODE));
    }
    NET_STATE.store(ns, Ordering::Relaxed);
    SOCK_ADDR[0].store(base + SOCK_P2P_RVA, Ordering::Relaxed);
    SOCK_ADDR[1].store(base + SOCK_IP_RVA, Ordering::Relaxed);
    CONTEXT_INIT_SLOT.store(slot, Ordering::Relaxed);
    STEAM_CONTEXT.store(ctx, Ordering::Relaxed);
    Ok(())
}

unsafe fn resolve_steam_exports() -> Result<(), String> {
    let h = GetModuleHandleW(crate::ffi::wide("steam_api.dll").as_ptr());
    if h == 0 {
        return Err("steam_api.dll not loaded".into());
    }
    for (name, slot) in [
        (&b"SteamAPI_ISteamNetworking_GetSocketInfo\0"[..], &F_SOCKET_INFO),
        (&b"SteamAPI_ISteamNetworking_GetSocketConnectionType\0"[..], &F_CONNECTION_TYPE),
        (&b"SteamAPI_ISteamNetworking_GetP2PSessionState\0"[..], &F_SESSION_STATE),
    ] {
        let f = GetProcAddress(h, name.as_ptr());
        if f.is_null() {
            return Err(format!("steam_api.dll has no {}", String::from_utf8_lossy(&name[..name.len() - 1])));
        }
        slot.store(f as usize, Ordering::Relaxed);
    }
    Ok(())
}

/// The game's ISteamNetworking, read the way the game reads it. Null if Steam is not up.
unsafe fn networking() -> *mut c_void {
    let slot = CONTEXT_INIT_SLOT.load(Ordering::Relaxed);
    let ctx = STEAM_CONTEXT.load(Ordering::Relaxed);
    if slot == 0 || ctx == 0 {
        return core::ptr::null_mut();
    }
    let f = core::ptr::read_volatile(slot as *const usize);
    if f == 0 {
        return core::ptr::null_mut();
    }
    let f: unsafe extern "C" fn(usize) -> usize = core::mem::transmute(f);
    let c = f(ctx);
    if c == 0 {
        return core::ptr::null_mut();
    }
    core::ptr::read_volatile((c + NETWORKING_FIELD) as *const *mut c_void)
}

// ---- call-site redirects (log the arguments, then call the game's own wrapper) -------------------

/// Points a `CALL rel32` at `hook` after checking it calls `wrapper`. Stores the original target
/// in `orig` first (the game may run the call the moment it changes).
unsafe fn redirect_call(base: usize, site: usize, wrapper: usize, hook: usize, orig: &AtomicUsize) -> Result<(), String> {
    let at = base + site;
    let b = bytes_at(at, 5);
    let target = (at + 5).wrapping_add(rd32(at + 1) as i32 as isize as usize);
    if b[0] != 0xE8 || target != base + wrapper {
        return Err(format!("call at {:#x} is {b:02x?}", IMAGE_BASE + site));
    }
    orig.store(target, Ordering::Relaxed);
    let rel = (hook.wrapping_sub(at + 5) as u32).to_le_bytes();
    if !write_code(at + 1, &rel) {
        return Err(format!("VirtualProtect failed at {:#x}", IMAGE_BASE + site));
    }
    Ok(())
}

/// The game's wrappers are cdecl and return the new handle through a hidden pointer (first
/// argument), which they also return.
type ConnectWrapper = unsafe extern "C" fn(*mut u32, u32, u32, i32) -> *mut u32;
type ListenWrapper = unsafe extern "C" fn(*mut u32, i32, u32, u32, u32) -> *mut u32;

type P2pWrapper = unsafe extern "C" fn(*mut u32, u32, u32, i32, i32, u32) -> *mut u32;

/// The join's first socket. The direct IP one (connect_hook) follows straight after.
unsafe extern "C" fn p2p_hook(out: *mut u32, id_low: u32, id_high: u32, vport: i32, timeout: i32, relay: u32) -> *mut u32 {
    let skip = !crate::net_route::join_begins((id_high as u64) << 32 | id_low as u64);
    SKIP_SOCKETS.store(skip, Ordering::Relaxed);
    if skip {
        *out = 0;
        return out;
    }
    let f: P2pWrapper = core::mem::transmute(O_P2P.load(Ordering::Relaxed));
    f(out, id_low, id_high, vport, timeout, relay)
}

/// The host IP the game passes here comes from its lobby record; where that is filled was not
/// traced, so its byte order is unconfirmed and none of its octets are logged (only whether it
/// is zero).
unsafe extern "C" fn connect_hook(out: *mut u32, ip: u32, port: u32, timeout: i32) -> *mut u32 {
    if SKIP_SOCKETS.load(Ordering::Relaxed) {
        *out = 0;
        return out;
    }
    let f: ConnectWrapper = core::mem::transmute(O_CONNECT.load(Ordering::Relaxed));
    let r = f(out, ip, port, timeout);
    let h = if r.is_null() { 0 } else { *r };
    let ip = if ip == 0 { "ip none (0)" } else { "ip hidden (byte order unconfirmed)" };
    crate::log!("net: join: direct IP socket to port {} ({ip}, timeout {timeout} s): handle {h:#x}", port & 0xFFFF);
    r
}

unsafe fn listen_logged(what: &str, out: *mut u32, vport: i32, ip: u32, port: u32, relay: u32) -> *mut u32 {
    let f: ListenWrapper = core::mem::transmute(O_LISTEN.load(Ordering::Relaxed));
    let r = f(out, vport, ip, port, relay);
    let h = if r.is_null() { 0 } else { *r };
    let bind = if ip == 0 { "all interfaces" } else { "one interface, ip hidden" };
    crate::log!(
        "net: {what}: listen socket on port {} ({bind}, relay {}): handle {h:#x}",
        port & 0xFFFF,
        if relay & 0xFF != 0 { "on" } else { "off" }
    );
    r
}

unsafe extern "C" fn self_test_listen_hook(out: *mut u32, vport: i32, ip: u32, port: u32, relay: u32) -> *mut u32 {
    listen_logged("self-test", out, vport, ip, port, relay)
}

unsafe extern "C" fn lobby_listen_hook(out: *mut u32, vport: i32, ip: u32, port: u32, relay: u32) -> *mut u32 {
    let r = listen_logged("host: lobby open", out, vport, ip, port, relay);
    if !r.is_null() {
        crate::net_route::lobby_opened(*r);
    }
    r
}

/// Replaces the first 5 bytes of the function at `at` (whole instructions, checked by the caller)
/// with a jump to `hook`. `orig` gets a copy of them that continues behind the jump.
pub unsafe fn detour5(at: usize, hook: usize, orig: &AtomicUsize) -> Result<(), String> {
    const MEM_COMMIT_RESERVE: u32 = 0x3000;
    let t = VirtualAlloc(core::ptr::null(), 16, MEM_COMMIT_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
    if t == 0 {
        return Err("VirtualAlloc failed".into());
    }
    let jump = |from: usize, to: usize| {
        let rel = (to.wrapping_sub(from + 5) as u32).to_le_bytes();
        [0xE9, rel[0], rel[1], rel[2], rel[3]]
    };
    core::ptr::copy_nonoverlapping(at as *const u8, t as *mut u8, 5);
    core::ptr::copy_nonoverlapping(jump(t + 5, at + 5).as_ptr(), (t + 5) as *mut u8, 5);
    FlushInstructionCache(GetCurrentProcess(), t as *const c_void, 16);
    orig.store(t, Ordering::Relaxed);
    if !write_code(at, &jump(at, hook)) {
        return Err("VirtualProtect failed".into());
    }
    Ok(())
}

pub fn tick_count() -> u32 {
    unsafe { GetTickCount() }
}

/// steam_api.dll, once it is loaded.
pub fn export_module() -> Option<HMODULE> {
    let h = unsafe { GetModuleHandleW(crate::ffi::wide("steam_api.dll").as_ptr()) };
    (h != 0).then_some(h)
}

// ---- the poll in SteamAPI_RunCallbacks -----------------------------------------------------------
//
// The game calls SteamAPI_RunCallbacks from its Steam thread (sub_ffb7e0: a loop of sub_ffa9f0
// and SleepEx(1)), inside a critical section, so it can run about 1000 times a second. The
// global reads (net state, handles) are done on every call; the Steam queries are throttled.

/// A socket that has been connected (or ended) this long is only re-read every SLOW_POLL_MS
/// (or net_poll_ms, if that is longer).
const STABLE_MS: u32 = 5000;
const SLOW_POLL_MS: u32 = 250;
/// net_poll_ms from the ini: least gap between Steam query rounds for an unsettled socket.
static POLL_MS: AtomicUsize = AtomicUsize::new(crate::config::NET_POLL_DEFAULT as usize);
/// QueryPerformanceFrequency, for timing a query round.
static QPC_FREQ: AtomicUsize = AtomicUsize::new(0);

fn qpc() -> i64 {
    let mut c = 0i64;
    unsafe { QueryPerformanceCounter(&mut c) };
    c
}

/// Microseconds between two QueryPerformanceCounter readings.
fn qpc_us(start: i64, end: i64) -> u32 {
    let f = QPC_FREQ.load(Ordering::Relaxed) as i64;
    if f <= 0 {
        return 0;
    }
    (((end - start).max(0) as i128 * 1_000_000) / f as i128).min(u32::MAX as i128) as u32
}
const SOCK_NAMES: [&str; 2] = ["P2P", "direct IP"];

#[derive(Clone, Copy)]
struct Sock {
    handle: u32,
    born: u32,
    status: i32,
    status_since: u32,
    kind: i32,
    remote: u64,
    last_query: u32,
    queried: bool,
    connected_after: Option<u32>,
    summarised: bool,
    /// Duration of the first Steam query round for this socket, and the longest seen (us).
    first_round_us: Option<u32>,
    max_round_us: u32,
}

impl Sock {
    const NONE: Sock = Sock { handle: 0, born: 0, status: i32::MIN, status_since: 0, kind: i32::MIN, remote: 0, last_query: 0, queried: false, connected_after: None, summarised: false, first_round_us: None, max_round_us: 0 };
}

struct Poll {
    net_state: u32,
    socks: [Sock; 2],
    session: Option<P2PSessionState>,
    session_remote: u64,
}

static POLL: Mutex<Poll> = Mutex::new(Poll { net_state: 0, socks: [Sock::NONE; 2], session: None, session_remote: 0 });

pub fn secs(ms: u32) -> String {
    format!("{}.{} s", ms / 1000, (ms % 1000) / 100)
}

fn summarise(name: &str, s: &mut Sock, now: u32, why: &str) {
    if s.summarised {
        return;
    }
    s.summarised = true;
    let connected = match s.connected_after {
        Some(ms) => format!("connected after {}", secs(ms)),
        None => "never connected".into(),
    };
    let status = if s.status == i32::MIN { "not read".to_string() } else { format!("{} ({})", s.status, socket_state_label(s.status)) };
    let kind = if s.kind == i32::MIN { "not read".to_string() } else { format!("{} ({})", s.kind, connection_type_label(s.kind)) };
    let rounds = match s.first_round_us {
        Some(first) => format!("Steam query round {first} us first, {} us max", s.max_round_us),
        None => "no Steam query round".into(),
    };
    crate::log!(
        "net: {name} socket {:#x} attempt over ({why}) after {}: {connected}; last status {status}; route {kind}; {rounds}",
        s.handle,
        secs(now.wrapping_sub(s.born))
    );
}

unsafe fn query_socket(net: *mut c_void, name: &str, s: &mut Sock, now: u32) {
    let info: GetSocketInfoFn = core::mem::transmute(F_SOCKET_INFO.load(Ordering::Relaxed));
    let ctype: GetSocketConnectionTypeFn = core::mem::transmute(F_CONNECTION_TYPE.load(Ordering::Relaxed));
    let (mut remote, mut status, mut ip, mut port) = (0u64, 0i32, 0u32, 0u16);
    if info(net, s.handle, &mut remote, &mut status, &mut ip, &mut port) == 0 {
        status = -1;
    }
    let kind = ctype(net, s.handle);
    s.last_query = now;
    s.queried = true;
    if remote != 0 {
        s.remote = remote;
    }
    if status != s.status || kind != s.kind {
        let age = secs(now.wrapping_sub(s.born));
        crate::log!(
            "net: {name} socket {:#x} at {age}: status {status} ({}), route {kind} ({}), remote {} {}:{port}",
            s.handle,
            socket_state_label(status),
            connection_type_label(kind),
            mask_steamid(remote),
            mask_ip(ip)
        );
        if status != s.status {
            s.status_since = now;
        }
        s.status = status;
        s.kind = kind;
        if status == 1 && s.connected_after.is_none() {
            s.connected_after = Some(now.wrapping_sub(s.born));
        }
        if (22..=25).contains(&status) {
            summarise(name, s, now, "Steam ended it");
        }
    }
}

unsafe fn query_session(net: *mut c_void, p: &mut Poll) {
    let remote = p.socks[0].remote;
    if remote == 0 {
        return;
    }
    let f: GetP2PSessionStateFn = core::mem::transmute(F_SESSION_STATE.load(Ordering::Relaxed));
    let mut st = P2PSessionState::default();
    if f(net, remote, &mut st) == 0 {
        // No session with that user (yet): not worth a line unless one was there before.
        if p.session.is_some() && p.session_remote == remote {
            crate::log!("net: P2P session with {}: gone", mask_steamid(remote));
            p.session = None;
        }
        return;
    }
    // The queue counters change all the time: compare only what says how the session is doing.
    let key = P2PSessionState { bytes_queued: 0, packets_queued: 0, ..st };
    if p.session_remote == remote && p.session == Some(key) {
        return;
    }
    p.session = Some(key);
    p.session_remote = remote;
    let addr = if st.remote_ip != 0 { format!(", remote {}:{}", mask_ip(st.remote_ip), st.remote_port) } else { String::new() };
    crate::log!(
        "net: P2P session with {}: active {}, connecting {}, error {} ({}), relay {}{addr}",
        mask_steamid(remote),
        st.connection_active,
        st.connecting,
        st.session_error,
        p2p_error_label(st.session_error),
        st.using_relay
    );
}

unsafe fn poll() {
    let Ok(mut p) = POLL.try_lock() else { return };
    let p = &mut *p;
    let now = GetTickCount();

    let ns = core::ptr::read_volatile(NET_STATE.load(Ordering::Relaxed) as *const u32);
    if ns != p.net_state {
        crate::log!("net: state {} -> {ns} ({})", p.net_state, net_state_label(ns));
        p.net_state = ns;
    }

    let mut any = false;
    for (i, s) in p.socks.iter_mut().enumerate() {
        let h = core::ptr::read_volatile(SOCK_ADDR[i].load(Ordering::Relaxed) as *const u32);
        // The Steam route logs its own; Steam's old API does not know that handle.
        let h = if crate::net_route::is_route_handle(h) { 0 } else { h };
        if h != s.handle {
            if s.handle != 0 {
                summarise(SOCK_NAMES[i], s, now, if h == 0 { "the game dropped it" } else { "the game replaced it" });
            }
            if h != 0 {
                crate::log!("net: {} socket {h:#x} created", SOCK_NAMES[i]);
            } else {
                crate::log!("net: {} socket gone", SOCK_NAMES[i]);
            }
            *s = Sock { handle: h, born: now, ..Sock::NONE };
        }
        any |= h != 0;
    }
    if !any {
        return;
    }

    // Read Steam often while a socket is connecting (so a failure is likely seen before the
    // game's callback destroys the socket), slowly once it has settled.
    let fast = POLL_MS.load(Ordering::Relaxed) as u32;
    let slow = SLOW_POLL_MS.max(fast);
    let due: [bool; 2] = core::array::from_fn(|i| {
        let s = &p.socks[i];
        let settled = (s.status == 1 || s.status == -1 || is_terminal(s.status)) && now.wrapping_sub(s.status_since) >= STABLE_MS;
        let gap = if settled { slow } else { fast };
        s.handle != 0 && (!s.queried || now.wrapping_sub(s.last_query) >= gap)
    });
    if !due[0] && !due[1] {
        return;
    }
    let t0 = qpc();
    let net = networking();
    if net.is_null() {
        return;
    }
    for (i, d) in due.iter().enumerate() {
        if *d {
            query_socket(net, SOCK_NAMES[i], &mut p.socks[i], now);
        }
    }
    if due[0] {
        query_session(net, p);
    }
    let us = qpc_us(t0, qpc());
    for (i, d) in due.iter().enumerate() {
        if *d {
            let s = &mut p.socks[i];
            s.first_round_us.get_or_insert(us);
            s.max_round_us = s.max_round_us.max(us);
        }
    }
}

/// SteamAPI_RunCallbacks from the game: look first (a failed socket is still there), then run
/// the callbacks (which may destroy it).
unsafe extern "C" fn run_callbacks() {
    if LOG_READY.load(Ordering::Relaxed) {
        poll();
    }
    crate::net_route::tick();
    let f: unsafe extern "C" fn() = core::mem::transmute(O_RUN_CALLBACKS.load(Ordering::Relaxed));
    f();
}

unsafe fn install_log(exe: HMODULE, base: usize) -> Result<(), String> {
    check_log_sites(base, exe)?;
    resolve_steam_exports()?;
    LOG_READY.store(true, Ordering::Relaxed);
    crate::log!("network: net_log: watching joins (Steam asked at most every {} ms while connecting)", POLL_MS.load(Ordering::Relaxed));
    if let Err(e) = redirect_call(base, CONNECT_CALL, CONNECT_WRAPPER, connect_hook as *const () as usize, &O_CONNECT) {
        crate::log!("network: net_log: direct IP target not logged: {e}");
    }
    if let Err(e) = redirect_call(base, SELF_TEST_LISTEN_CALL, LISTEN_WRAPPER, self_test_listen_hook as *const () as usize, &O_LISTEN) {
        crate::log!("network: net_log: self-test not logged: {e}");
    }
    Ok(())
}

/// The join fix and the Steam route. The calls they need are redirected before the hooks go in, so
/// a mismatch leaves the game's own joining in place.
unsafe fn install_route(exe: HMODULE, base: usize, n: &NetConfig) -> Result<(), String> {
    if O_CONNECT.load(Ordering::Relaxed) == 0 {
        redirect_call(base, CONNECT_CALL, CONNECT_WRAPPER, connect_hook as *const () as usize, &O_CONNECT)?;
    }
    redirect_call(base, P2P_CALL, P2P_WRAPPER, p2p_hook as *const () as usize, &O_P2P)?;
    redirect_call(base, LOBBY_LISTEN_CALL, LISTEN_WRAPPER, lobby_listen_hook as *const () as usize, &O_LISTEN)?;
    crate::net_route::install(exe, n)
}

unsafe fn hook_run_callbacks(exe: HMODULE) -> Result<(), String> {
    let slot = crate::iat::find_slot(exe, "steam_api.dll", "SteamAPI_RunCallbacks").ok_or("steam_api.dll!SteamAPI_RunCallbacks not imported")?;
    O_RUN_CALLBACKS.store(core::ptr::read_volatile(slot), Ordering::Relaxed);
    crate::iat::hook(exe, "steam_api.dll", "SteamAPI_RunCallbacks", run_callbacks as *const () as usize)?;
    Ok(())
}

/// Applies the network settings to the loaded game. Call once at startup, from Napoleon.exe only.
/// The byte patches, the join fix and the Steam route do not depend on logging; the log's own
/// hooks are installed only when there is a log to write to (`log_on`, the ini's `log`) and
/// net_log is on.
pub unsafe fn install(exe: HMODULE, n: &NetConfig, log_on: bool) {
    let base = exe as usize;
    apply_patches(base, n);
    let want_log = log_on && n.net_log;
    let want_route = n.join_fix || n.steam_route || want_log;
    if !want_route {
        return;
    }
    // Everything below runs from SteamAPI_RunCallbacks: without that hook nothing is installed.
    if let Err(e) = hook_run_callbacks(exe) {
        crate::log!("network: join_fix, steam_route and net_log NOT available: {e}");
        return;
    }
    if want_log {
        POLL_MS.store(n.net_poll_ms as usize, Ordering::Relaxed);
        let mut f = 0i64;
        QueryPerformanceFrequency(&mut f);
        QPC_FREQ.store(f.max(0) as usize, Ordering::Relaxed);
        if let Err(e) = install_log(exe, base) {
            crate::log!("network: net_log: socket states not logged: {e}");
        }
    }
    match install_route(exe, base, n) {
        Ok(()) => {
            if n.join_fix || n.steam_route {
                crate::log!("network: join_fix: on (one failed socket no longer ends the join)");
            }
            if n.steam_route {
                crate::log!(
                    "network: steam_route: on ({})",
                    if n.steam_route_test { "TEST: joins use only Steam's relays".into() } else { format!("joins also try Steam's newer networking after {} s", n.steam_route_delay_seconds) }
                );
            }
        }
        Err(e) => crate::log!("network: join_fix, steam_route and the event log NOT applied: {e} (different game version?)"),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A copy of the real Napoleon.exe (NAPOLEON_EXE), mapped but not run. None when it is not set.
    pub fn map_game() -> Option<HMODULE> {
        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryExW(name: *const u16, file: isize, flags: u32) -> HMODULE;
        }
        const DONT_RESOLVE_DLL_REFERENCES: u32 = 0x1;
        let Ok(path) = std::env::var("NAPOLEON_EXE") else {
            eprintln!("NAPOLEON_EXE not set: game exe test skipped");
            return None;
        };
        let h = unsafe { LoadLibraryExW(crate::ffi::wide(&path).as_ptr(), 0, DONT_RESOLVE_DLL_REFERENCES) };
        assert!(h != 0, "could not map {path}");
        Some(h)
    }


    #[test]
    fn join_window_default_matches_the_game() {
        assert_eq!(join_window_bytes(JOIN_WINDOW_DEFAULT), JOIN_WINDOW_OLD);
        assert_eq!(join_window_bytes(40), [0xC7, 0x45, 0x30, 0x40, 0x9C, 0x00, 0x00]);
        assert_eq!(join_window_bytes(300), [0xC7, 0x45, 0x30, 0xE0, 0x93, 0x04, 0x00]);
    }

    #[test]
    fn socket_timeout_default_matches_the_game() {
        assert_eq!(socket_timeout_bytes(SOCKET_TIMEOUT_DEFAULT), SOCKET_TIMEOUT_OLD);
        assert_eq!(socket_timeout_bytes(25), [0x6A, 0x19]);
        assert_eq!(socket_timeout_bytes(120), [0x6A, 0x78]);
    }

    #[test]
    fn privacy_masks() {
        assert_eq!(mask_steamid(76561198000001234), "\u{2026}1234");
        assert_eq!(mask_steamid(76561198000000007), "\u{2026}0007");
        assert_eq!(mask_steamid(0), "none");
        assert_eq!(mask_ip(0xC0A8_0105), "192.168.x.x");
        assert_eq!(mask_ip(0x1900_0001), "25.0.x.x");
        assert_eq!(mask_ip(0), "none");
        QPC_FREQ.store(10_000_000, Ordering::Relaxed);
        assert_eq!(qpc_us(0, 25_000), 2500);
        assert_eq!(qpc_us(10, 5), 0);
    }

    #[test]
    fn session_state_layout() {
        assert_eq!(core::mem::size_of::<P2PSessionState>(), 20);
        assert_eq!(core::mem::offset_of!(P2PSessionState, session_error), 2);
        assert_eq!(core::mem::offset_of!(P2PSessionState, using_relay), 3);
        assert_eq!(core::mem::offset_of!(P2PSessionState, remote_ip), 12);
        assert_eq!(core::mem::offset_of!(P2PSessionState, remote_port), 16);
    }

    #[test]
    fn labels() {
        assert_eq!(socket_state_label(23), "timeout during connect");
        assert_eq!(connection_type_label(2), "UDP relay");
        assert_eq!(p2p_error_label(4), "timeout");
        assert_eq!(net_state_label(2), "connecting");
        assert_eq!(net_state_label(3), "in a game or hosting");
        assert_eq!(net_state_label(4), "self-test");
        assert_eq!(socket_state_label(12), "got the other side's addresses");
        assert_eq!(net_state_label(1), "?");
        assert!(is_terminal(25) && is_terminal(0) && !is_terminal(1) && !is_terminal(2));
    }

    /// Checks every site against a copy of the real game exe, mapped (not run) at whatever base
    /// Windows picks, so the rebasing is tested too. Set NAPOLEON_EXE to a copy of Napoleon.exe;
    /// skipped when it is not set. The patches are written to the mapped copy only, never the file.
    #[test]
    fn sites_match_the_game_exe() {
        let Some(h) = map_game() else { return };
        unsafe {
            let base = h as usize;
            eprintln!("mapped at {base:#x}");
            check_log_sites(base, h).expect("log sites");
            let slot = crate::iat::slot_addr(h, "steam_api.dll", "SteamAPI_RunCallbacks").unwrap();
            assert_eq!(slot, base + rva(0x130_7628));

            let mut sites: Vec<(usize, Vec<u8>, Vec<u8>)> = vec![(RELAY_JOIN_SITE, RELAY_JOIN_OLD.to_vec(), RELAY_JOIN_NEW.to_vec())];
            for r in RELAY_HOST_SITES {
                sites.push((r, RELAY_HOST_OLD.to_vec(), RELAY_HOST_NEW.to_vec()));
            }
            sites.push((JOIN_WINDOW_SITE, JOIN_WINDOW_OLD.to_vec(), join_window_bytes(40).to_vec()));
            for r in SOCKET_TIMEOUT_SITES {
                sites.push((r, SOCKET_TIMEOUT_OLD.to_vec(), socket_timeout_bytes(25).to_vec()));
            }
            for (r, old, _) in &sites {
                assert_eq!(bytes_at(base + r, old.len()), &old[..], "original bytes at {:#x}", IMAGE_BASE + r);
            }
            let n = NetConfig { relay_join: true, relay_host: true, join_window_seconds: 40, socket_timeout_seconds: 25, ..NetConfig::default() };
            apply_patches(base, &n);
            for (r, _, new) in &sites {
                assert_eq!(bytes_at(base + r, new.len()), &new[..], "patched bytes at {:#x}", IMAGE_BASE + r);
            }
            // Applying again finds patched bytes, so nothing is written twice.
            apply_patches(base, &n);

            let o = AtomicUsize::new(0);
            let fake = 0x1234_5678usize;
            redirect_call(base, CONNECT_CALL, CONNECT_WRAPPER, fake, &o).expect("connect call");
            assert_eq!(o.load(Ordering::Relaxed), base + CONNECT_WRAPPER);
            let at = base + CONNECT_CALL;
            assert_eq!((at + 5).wrapping_add(rd32(at + 1) as usize), fake);
            redirect_call(base, P2P_CALL, P2P_WRAPPER, fake, &o).expect("P2P call");
            for s in [SELF_TEST_LISTEN_CALL, LOBBY_LISTEN_CALL] {
                redirect_call(base, s, LISTEN_WRAPPER, fake, &o).expect("listen call");
            }
            assert!(redirect_call(base, CONNECT_CALL, CONNECT_WRAPPER, fake, &o).is_err(), "a redirected call must not match again");
        }
    }

    #[test]
    fn rvas() {
        assert_eq!(RELAY_JOIN_SITE, 0xBF_8F42);
        assert_eq!(NET_STATE_RVA, 0x109_64A0);
        assert_eq!(STEAM_CONTEXT_RVA, 0x106_3170);
    }
}
