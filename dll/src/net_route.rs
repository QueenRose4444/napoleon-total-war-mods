//! The Steam route: a third way to join, next to the game's own two sockets, over Steam's current
//! networking (steam_sockets.rs), which can always fall back to Valve's relays. And the fix for how
//! the game handles its join sockets (net_rules.rs). EXPERIMENTAL.
//!
//! The route is shown to the game as one of its own sockets. It gets a made-up handle; the game's
//! thin wrappers around ISteamNetworking (send, receive, info, destroy) pass that handle to us and
//! every other handle to Steam as before; "connected" and "disconnected" are put into the game's own
//! event queue. The game's handshake and lockstep traffic run over it unchanged.
//!
//! Both players need it for the route to connect. With someone who does not have it the game's own
//! two sockets are used, exactly as before.
//!
//! Threads: the game's Steam thread calls SteamAPI_RunCallbacks (and so tick() and on_change());
//! its main thread calls the wrappers and handles the events. Both hold the game's Steam critical
//! section at times, so ROUTE is never held while calling into the game.

use crate::config::NetConfig;
use crate::ffi::{GetProcAddress, HMODULE};
use crate::net::{detour5, export_module, mask_steamid, net_state_label, rva, secs, socket_state_label, tick_count};
use crate::net_rules::*;
use crate::steam_sockets::{self as ss, conn_state_label, Sockets};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
}

/// The virtual port both sides use: any small number, the same in every version of this DLL.
const VPORT: i32 = 180;
/// Our handles: 0x5E57nnnn. Steam's own handles are far smaller.
const HANDLE_TAG: u32 = 0x5E57_0000;

pub fn is_route_handle(h: u32) -> bool {
    h & 0xFFFF_0000 == HANDLE_TAG
}

// ---- game code and data --------------------------------------------------------------------------

/// sub_449490(event*): the game's handler for socket events, on its main thread.
const EVENT_HANDLER: usize = rva(0x44_9490);
const EVENT_HANDLER_HEAD: [u8; 5] = [0x83, 0xEC, 0x54, 0x53, 0x55]; // SUB ESP,54; PUSH EBX; PUSH EBP
/// The wrappers, each starting with the 5-byte PUSH of the Steam context.
const W_DESTROY_LISTEN: usize = rva(0xFF_8FE0);
const W_DESTROY: usize = rva(0xFF_9010);
const W_AVAILABLE: usize = rva(0xFF_9040);
const W_RETRIEVE: usize = rva(0xFF_9330);
const W_SEND: usize = rva(0xFF_93B0);
const W_INFO: usize = rva(0xFF_93E0);
const STEAM_CONTEXT: usize = rva(0x146_3170);

/// The game's SocketStatusCallback_t handler (copies the event into its queue) and the pointer to
/// its callback object.
const QUEUE_EVENT: usize = rva(0xFF_91E0);
const QUEUE_EVENT_HEAD: [u8; 6] = [0x81, 0xEC, 0x1C, 0x01, 0x00, 0x00];
const EVENT_OBJECT: usize = rva(0x176_3C60);

const NET_STATE: usize = rva(0x149_64A0);
const SLOTS: usize = rva(0x146_DDF0); // 16 x { p2p, ip, kind }
const SLOT_USED: usize = rva(0x149_64A4); // 16 bytes
/// `MOV byte [is host],0` and `MOV byte [stop asked],0` in sub_447df0, which say where they are.
const IS_HOST: usize = rva(0x146_DEB2);
const IS_HOST_WRITE: usize = rva(0x44_7F76);
const STOP_ASKED: usize = rva(0x146_DEB3);
const STOP_ASKED_WRITE: usize = rva(0x44_7F8E);

static BASE: AtomicUsize = AtomicUsize::new(0);
static CFG: OnceLock<NetConfig> = OnceLock::new();

unsafe fn game32(at: usize) -> *mut u32 {
    (BASE.load(Ordering::Relaxed) + at) as *mut u32
}
unsafe fn net_state() -> u32 {
    game32(NET_STATE).read_volatile()
}
unsafe fn game_flag(at: usize) -> bool {
    (game32(at) as *const u8).read_volatile() != 0
}

/// SocketStatusCallback_t.
#[repr(C)]
#[derive(Clone, Copy)]
struct SocketEvent {
    sock: u32,
    listen: u32,
    remote: [u32; 2],
    status: i32,
}

// ---- state ---------------------------------------------------------------------------------------

struct Conn {
    handle: u32,
    conn: u32,
    remote: u64,
    incoming: bool,
    born: u32,
    state: i32,
    last_look: u32,
    /// The game has been told it is connected.
    announced: bool,
    /// The game uses it for its join (joining side).
    in_use: bool,
    /// Steam says it is over / the game has dealt with that.
    over: bool,
    done: bool,
    connected_at: Option<u32>,
    ping_logged: bool,
    /// The message the game has been told the size of but has not fetched yet.
    next: Option<Vec<u8>>,
    /// Messages logged so far (route test only).
    traced: u32,
}

impl Conn {
    /// Route test: logs the first messages of a connection (kind, size and the game's 9-byte header).
    fn trace(&mut self, what: &str, m: &[u8]) {
        if self.traced < 60 && cfg().steam_route_test {
            self.traced += 1;
            crate::log!("net: Steam route {:#x}: {what} {} bytes {:02x?}", self.handle, m.len(), &m[..m.len().min(9)]);
        }
    }
}

struct Join {
    host: u64,
    began: u32,
    attempt_ended: Option<u32>,
}

struct Route {
    sockets: Option<Sockets>,
    last_open_try: Option<u32>,
    open_error: String,
    relay_status: i32,
    last_relay_look: u32,
    net_state: u32,
    state_since: u32,
    /// The game's lobby listen socket (0 = not hosting), ours, and since when ours is unwanted.
    lobby: u32,
    listen: u32,
    unwanted_since: Option<u32>,
    conns: Vec<Conn>,
    join: Option<Join>,
    cancel_sent: bool,
    counter: u32,
}

const EMPTY: Route = Route {
    sockets: None,
    last_open_try: None,
    open_error: String::new(),
    relay_status: 0,
    last_relay_look: 0,
    net_state: 0,
    state_since: 0,
    lobby: 0,
    listen: 0,
    unwanted_since: None,
    conns: Vec::new(),
    join: None,
    cancel_sent: false,
    counter: 0,
};
static ROUTE: Mutex<Route> = Mutex::new(EMPTY);

/// Logs a step that took so long that the game may have stood still for it.
struct Slow(&'static str, u32);
const SLOW_MS: u32 = 100;
impl Slow {
    fn new(what: &'static str) -> Slow {
        Slow(what, tick_count())
    }
}
impl Drop for Slow {
    fn drop(&mut self) {
        let ms = tick_count().wrapping_sub(self.1);
        if ms >= SLOW_MS && CFG.get().is_some_and(|c| c.net_log) {
            crate::log!("net: Steam route: slow step: {} took {ms} ms (thread {})", self.0, unsafe { GetCurrentThreadId() });
        }
    }
}

fn route() -> MutexGuard<'static, Route> {
    let _t = Slow::new("waiting for the other thread");
    ROUTE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Steam's own explanation of a closed connection, safe for a log that gets posted: no control
/// characters, and long numbers (SteamIDs) and IP addresses blanked.
fn scrub(s: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    for ch in s.chars().chain(Some(' ')) {
        if ch.is_ascii_hexdigit() || ch == '.' || ch == ':' {
            word.push(ch);
            continue;
        }
        let digits = word.bytes().filter(u8::is_ascii_digit).count();
        let dots = word.trim_end_matches('.').matches('.').count();
        let colons = word.matches(':').count(); // IPv6, or [U:1:n]
        out.push_str(if digits >= 6 || dots >= 3 || (colons >= 2 && digits > 0) { "#" } else { &word });
        word.clear();
        out.push(if ch.is_control() { ' ' } else { ch });
    }
    out.trim_end().to_string()
}

fn cfg() -> &'static NetConfig {
    CFG.get().expect("set before any hook")
}

impl Route {
    fn new_handle(&mut self) -> u32 {
        self.counter = (self.counter + 1) & 0xFFFF;
        HANDLE_TAG | self.counter
    }
    fn conn(&mut self, handle: u32) -> Option<&mut Conn> {
        self.conns.iter_mut().find(|c| c.handle == handle)
    }
    fn add(&mut self, conn: u32, remote: u64, incoming: bool, now: u32) -> u32 {
        let handle = self.new_handle();
        self.conns.push(Conn {
            handle,
            conn,
            remote,
            incoming,
            born: now,
            state: ss::ST_NONE,
            last_look: now,
            announced: false,
            in_use: false,
            over: false,
            done: false,
            connected_at: None,
            ping_logged: false,
            next: None,
            traced: 0,
        });
        handle
    }
    /// The route attempt of the current join is over: it may be tried again after a moment.
    fn attempt_over(&mut self, now: u32) {
        if let Some(j) = &mut self.join {
            j.attempt_ended = Some(now);
        }
    }
    /// The join has a route attempt that can still get somewhere.
    fn attempt_running(&self) -> bool {
        self.conns.iter().any(|c| !c.incoming && !c.over)
    }
    /// Steam says this connection is over and the game knows (or need not know): tick() removes it.
    fn mark_done(&mut self, handle: u32, now: u32) {
        let Some(c) = self.conn(handle) else { return };
        c.over = true;
        c.done = true;
        c.in_use = false;
        if !c.incoming {
            self.attempt_over(now);
        }
    }
    /// Closes and forgets the connections `which` picks.
    unsafe fn drop_conns(&mut self, linger: bool, which: impl Fn(&Conn) -> bool) {
        let Some(s) = self.sockets else { return };
        self.conns.retain(|c| {
            let go = which(c);
            if go {
                s.close(c.conn, linger);
            }
            !go
        });
    }
}

// ---- the wrappers --------------------------------------------------------------------------------

static O_DESTROY_LISTEN: AtomicUsize = AtomicUsize::new(0);
static O_DESTROY: AtomicUsize = AtomicUsize::new(0);
static O_AVAILABLE: AtomicUsize = AtomicUsize::new(0);
static O_RETRIEVE: AtomicUsize = AtomicUsize::new(0);
static O_SEND: AtomicUsize = AtomicUsize::new(0);
static O_INFO: AtomicUsize = AtomicUsize::new(0);
static O_EVENT: AtomicUsize = AtomicUsize::new(0);

macro_rules! original {
    ($slot:expr, ($($t:ty),*) -> $r:ty, $($a:expr),*) => {{
        let f: unsafe extern "C" fn($($t),*) -> $r = core::mem::transmute($slot.load(Ordering::Relaxed));
        f($($a),*)
    }};
}

unsafe extern "C" fn w_available(sock: u32, size: *mut u32) -> u32 {
    if !is_route_handle(sock) {
        return original!(O_AVAILABLE, (u32, *mut u32) -> u32, sock, size);
    }
    let _t = Slow::new("the game's available call");
    let mut r = route();
    let s = r.sockets;
    let n = r.conn(sock).zip(s).and_then(|(c, s)| {
        if c.next.is_none() {
            c.next = s.receive(c.conn);
            if let Some(m) = c.next.clone() {
                c.trace("got", &m);
            }
        }
        c.next.as_ref().map(|m| m.len() as u32)
    });
    if !size.is_null() {
        *size = n.unwrap_or(0);
    }
    n.is_some() as u32
}

unsafe extern "C" fn w_retrieve(sock: u32, dest: *mut u8, room: u32, size: *mut u32) -> u32 {
    if !is_route_handle(sock) {
        return original!(O_RETRIEVE, (u32, *mut u8, u32, *mut u32) -> u32, sock, dest, room, size);
    }
    let _t = Slow::new("the game's retrieve call");
    let mut r = route();
    let s = r.sockets;
    let m = r.conn(sock).zip(s).and_then(|(c, s)| c.next.take().or_else(|| s.receive(c.conn)));
    if !size.is_null() {
        *size = m.as_ref().map_or(0, |m| m.len().min(room as usize) as u32);
    }
    let Some(m) = m else { return 0 };
    if dest.is_null() {
        return 0;
    }
    core::ptr::copy_nonoverlapping(m.as_ptr(), dest, m.len().min(room as usize));
    1
}

unsafe extern "C" fn w_send(sock: u32, data: *const u8, len: u32, reliable: u32) -> u32 {
    if !is_route_handle(sock) {
        return original!(O_SEND, (u32, *const u8, u32, u32) -> u32, sock, data, len, reliable);
    }
    let _t = Slow::new("the game's send call");
    let mut r = route();
    let s = r.sockets;
    r.conn(sock).zip(s).is_some_and(|(c, s)| {
        let ok = s.send(c.conn, data, len, reliable & 0xFF != 0);
        if !data.is_null() {
            c.trace(if ok { "sent" } else { "NOT sent" }, core::slice::from_raw_parts(data, len as usize));
        }
        ok
    }) as u32
}

unsafe extern "C" fn w_info(sock: u32, id: *mut u64, status: *mut i32, ip: *mut u32, port: *mut u16) -> u32 {
    if !is_route_handle(sock) {
        return original!(O_INFO, (u32, *mut u64, *mut i32, *mut u32, *mut u16) -> u32, sock, id, status, ip, port);
    }
    let _t = Slow::new("the game's info call");
    let mut r = route();
    let s = r.sockets;
    // Asked live: during its handshake the game waits in a loop on "is this socket still there".
    let Some((c, s)) = r.conn(sock).zip(s) else { return 0 };
    if !s.info(c.conn).is_some_and(|i| i.state == ss::ST_CONNECTED) {
        return 0;
    }
    if !id.is_null() {
        id.write_unaligned(c.remote);
    }
    if !status.is_null() {
        *status = SOCK_CONNECTED;
    }
    if !ip.is_null() {
        *ip = 0;
    }
    if !port.is_null() {
        *port = 0;
    }
    1
}

unsafe extern "C" fn w_destroy(sock: u32, notify: u32) -> u32 {
    if !is_route_handle(sock) {
        return original!(O_DESTROY, (u32, u32) -> u32, sock, notify);
    }
    let _t = Slow::new("the game's destroy call");
    let mut r = route();
    let known = r.conn(sock).is_some();
    // Linger: what the game sent just before closing (a refusal, a goodbye) still goes out.
    r.drop_conns(true, |c| c.handle == sock);
    known as u32
}

unsafe extern "C" fn w_destroy_listen(sock: u32, notify: u32) -> u32 {
    {
        let mut r = route();
        if sock != 0 && r.lobby == sock {
            r.lobby = 0;
            // Players still connecting to this lobby must not turn up in the next one.
            // (The game has closed the ones it let in before it closes the lobby.)
            r.drop_conns(false, |c| c.incoming);
            if r.listen == u32::MAX {
                r.listen = 0;
            }
        }
    }
    original!(O_DESTROY_LISTEN, (u32, u32) -> u32, sock, notify)
}

/// `tell`: the other side learns of it at once. A host that already took this connection waits up to
/// 10 s on it otherwise, and does not answer the one that won.
unsafe fn destroy(sock: u32, tell: bool) {
    if sock != 0 {
        w_destroy(sock, tell as u32);
    }
}

// ---- called by the join and host hooks in net.rs (main thread) -----------------------------------

/// The game is opening its two sockets to `host`. Returns false if it should not (route test).
pub fn join_begins(host: u64) -> bool {
    let Some(c) = CFG.get() else { return true };
    let now = tick_count();
    let mut r = route();
    let same = r.join.as_ref().is_some_and(|j| j.host == host) && !r.cancel_sent;
    if !same {
        unsafe { r.drop_conns(false, |c| !c.incoming && !c.in_use) };
        r.join = Some(Join { host, began: now, attempt_ended: None });
        crate::log!("net: join: to host {}{}", mask_steamid(host), if c.steam_route && c.steam_route_test { " (route test: the game's own two sockets are not used)" } else { "" });
    } else {
        crate::log!("net: join: the game tries again ({} into the join)", secs(now.wrapping_sub(r.join.as_ref().map_or(now, |j| j.began))));
    }
    !(c.steam_route && c.steam_route_test)
}

/// The game opened the listen socket of a lobby.
pub fn lobby_opened(listen: u32) {
    if CFG.get().is_some() {
        route().lobby = listen;
    }
}

// ---- events (main thread) ------------------------------------------------------------------------

unsafe extern "C" fn on_event(p: *const SocketEvent) {
    // The game's record is not aligned (3 bytes into its queue entry).
    let ev = core::ptr::read_unaligned(p);
    let id = (ev.remote[1] as u64) << 32 | ev.remote[0] as u64;
    let (slot_p2p, slot_ip) = (game32(SLOTS), game32(SLOTS + 4));
    let ours = is_route_handle(ev.sock);
    let e = Event {
        net_state: net_state(),
        host: game_flag(IS_HOST),
        cancelled: game_flag(STOP_ASKED),
        sock: ev.sock,
        status: ev.status,
        p2p: slot_p2p.read_volatile(),
        ip: slot_ip.read_volatile(),
        // One that ended before the game heard it had connected must not win.
        route: ours && route().conn(ev.sock).is_some_and(|c| !c.incoming && !(c.over && ev.status == SOCK_CONNECTED)),
    };
    let c = cfg();
    if ours && c.steam_route_test {
        crate::log!("net: Steam route: main thread x87 control word {:#06x} (bits 0x300: 0 single, 0x200 double precision)", ss::x87_control());
    }
    let action = if c.join_fix || c.steam_route { decide(&e) } else { Action::Pass };
    let name = match () {
        _ if ours => "Steam route",
        _ if e.sock == 0 => "no",
        _ if e.net_state != NS_IDLE && e.sock == e.p2p => "P2P",
        _ if e.net_state != NS_IDLE && e.sock == e.ip => "direct IP",
        _ => "other",
    };
    let note = match action {
        Action::Pass => "",
        Action::Ignore => ": not part of this join, ignored",
        Action::Close => ": not needed, closed",
        Action::HalfFailed => ": this way failed, the other one keeps trying",
        Action::Won => ": connected first, the other way is closed",
        Action::RouteWon => ": connected first, the game's own sockets are closed",
        Action::Later => ": kept for the game's next try",
        Action::Cancel => ": the game stopped the join (its time ran out, or it was cancelled)",
    };
    crate::log!(
        "net: event: {name} socket {:#x} {} ({}) from {} while {}{note}",
        ev.sock,
        ev.status,
        socket_state_label(ev.status),
        mask_steamid(id),
        net_state_label(e.net_state)
    );
    if ours && is_over(ev.status) && action != Action::Pass {
        route().mark_done(ev.sock, tick_count());
    }
    match action {
        Action::Pass => {}
        Action::Ignore => return,
        Action::Close => {
            let ours_out = route().conn(ev.sock).is_some_and(|c| !c.incoming);
            destroy(ev.sock, true);
            if ours_out {
                route().attempt_over(tick_count());
            }
            return;
        }
        Action::Later => {
            if let Some(c) = route().conn(ev.sock) {
                c.announced = false;
            }
            return;
        }
        Action::HalfFailed => {
            destroy(ev.sock, false);
            if ev.sock == e.p2p {
                slot_p2p.write_volatile(0);
            } else {
                slot_ip.write_volatile(0);
            }
            return;
        }
        Action::Won => {
            if ev.sock == e.p2p {
                slot_ip.write_volatile(0);
                destroy(e.ip, true);
            } else {
                slot_p2p.write_volatile(0);
                destroy(e.p2p, true);
            }
            // Now, not in tick(): that cannot run during the handshake, and a host that took the
            // route's connection first would wait on it for 10 s.
            route().drop_conns(false, |c| !c.incoming);
        }
        Action::RouteWon | Action::Cancel => {
            let win = action == Action::RouteWon;
            slot_p2p.write_volatile(if win { ev.sock } else { 0 });
            slot_ip.write_volatile(0);
            destroy(e.p2p, true);
            destroy(e.ip, true);
            let mut r = route();
            if win {
                if let Some(c) = r.conn(ev.sock) {
                    c.in_use = true;
                }
            } else {
                // tick() may not have seen the stop yet: a new join of this host starts from zero.
                r.drop_conns(false, |c| !c.incoming);
                r.join = None;
            }
        }
    }

    let t0 = tick_count();
    original!(O_EVENT, (*const SocketEvent) -> (), p);
    let took = secs(tick_count().wrapping_sub(t0));

    if ev.status == SOCK_CONNECTED && e.net_state == NS_JOINING {
        if net_state() == NS_ACTIVE {
            crate::log!("net: join: IN, over the {name} socket (the host answered in {took})");
        } else {
            crate::log!("net: join: connected, but the host did not finish the game's handshake ({took})");
            if ours {
                // The game closes only sockets that still answer, so a dropped one is ours to close.
                let mut r = route();
                r.drop_conns(false, |c| c.handle == ev.sock);
                r.attempt_over(tick_count());
            }
        }
    } else if ev.status == SOCK_CONNECTED && e.net_state == NS_ACTIVE && e.host {
        let slot = (0..16).find(|i| game_flag(SLOT_USED + i) && (*game32(SLOTS + i * 12) == ev.sock || *game32(SLOTS + i * 12 + 4) == ev.sock));
        match slot {
            Some(i) => crate::log!("net: host: player {} let in as number {i} ({took})", mask_steamid(id)),
            None => crate::log!("net: host: player {} connected but was not let in ({took}): full, busy with another player, or no handshake", mask_steamid(id)),
        }
    }
    if ours && is_over(ev.status) {
        route().mark_done(ev.sock, tick_count());
    }
}

/// Puts an event into the game's queue the way its own Steam callback does (Steam thread).
unsafe fn queue_event(sock: u32, remote: u64, status: i32) {
    let base = BASE.load(Ordering::Relaxed);
    let obj = game32(EVENT_OBJECT).read_volatile() as usize;
    if obj == 0 {
        return;
    }
    let ev = SocketEvent { sock, listen: 0, remote: [remote as u32, (remote >> 32) as u32], status };
    // CCallback: +0xc the object, +0x10 the handler.
    let this = *((obj + 0xC) as *const usize);
    let f: unsafe extern "thiscall" fn(usize, *const SocketEvent) = core::mem::transmute(base + QUEUE_EVENT);
    f(this, &ev);
}

// ---- Steam thread --------------------------------------------------------------------------------

/// A Steam route connection changed (inside SteamAPI_RunCallbacks). Only new incoming ones are
/// handled here; tick() reads the state of the others.
unsafe fn on_change(c: &ss::StatusChanged) {
    if c.info.state != ss::ST_CONNECTING || c.info.listen == 0 {
        return;
    }
    let mut r = route();
    let Some(s) = r.sockets else { return };
    if c.info.listen != r.listen || r.conns.iter().any(|k| k.conn == c.conn) {
        return;
    }
    let remote = c.info.remote.steam_id();
    if r.lobby == 0 || remote == 0 {
        s.close(c.conn, false);
        return;
    }
    let result = s.accept(c.conn);
    if result != 1 {
        crate::log!("net: Steam route: {} wants to join, accepting failed (Steam result {result})", mask_steamid(remote));
        s.close(c.conn, false);
        return;
    }
    let h = r.add(c.conn, remote, true, tick_count());
    crate::log!("net: Steam route {h:#x}: {} wants to join, accepted", mask_steamid(remote));
}

const OPEN_RETRY_MS: u32 = 1000;
/// How often a connection's state is read: while it is being made, and after.
const LOOK_NEW_MS: u32 = 20;
const LOOK_OLD_MS: u32 = 100;
/// Closing the listen socket cuts its connections, so what is still being sent gets this long.
const LISTEN_LINGER_MS: u32 = 2000;

unsafe fn open_sockets(r: &mut Route, now: u32) {
    if r.last_open_try.is_some_and(|t| now.wrapping_sub(t) < OPEN_RETRY_MS) {
        return;
    }
    r.last_open_try = Some(now);
    let Some(h) = export_module() else { return };
    match Sockets::open(|n| GetProcAddress(h, n.as_ptr())) {
        Ok(s) => {
            ss::SLOW_CALL.set(|what, ms| crate::log!("net: Steam route: slow Steam call: {what} took {ms} ms")).ok();
            ss::on_status_changed(GetProcAddress(h, b"SteamAPI_RegisterCallback\0".as_ptr()), on_change);
            s.init_relay();
            s.init_auth();
            r.sockets = Some(s);
            crate::log!("net: Steam route: ready to use, measuring Steam's relays");
        }
        Err(e) if e != r.open_error => {
            crate::log!("net: Steam route: not available yet: {e}");
            r.open_error = e;
        }
        Err(_) => {}
    }
}

unsafe fn look_at_conns(r: &mut Route, s: Sockets, now: u32, ns: u32, stopped: bool, events: &mut Vec<(u32, u64, i32)>) {
    let hosting = r.lobby != 0;
    let mut attempt_ended = false;
    for c in r.conns.iter_mut().filter(|c| !c.over) {
        let gap = if c.state == ss::ST_CONNECTED { LOOK_OLD_MS } else { LOOK_NEW_MS };
        // Something to announce does not wait for the next look.
        let waiting = c.state == ss::ST_CONNECTED && !c.announced;
        if !waiting && now.wrapping_sub(c.last_look) < gap {
            continue;
        }
        c.last_look = now;
        let info = s.info(c.conn);
        let state = info.as_ref().map_or(ss::ST_PROBLEM, |i| i.state);
        let age = secs(now.wrapping_sub(c.born));
        if state != c.state {
            c.state = state;
            let how = match &info {
                Some(i) if state == ss::ST_CONNECTED && i.relayed() => format!(", relayed by Steam (relay {})", i.relay_code()),
                Some(_) if state == ss::ST_CONNECTED => ", direct".into(),
                Some(i) if state == ss::ST_CLOSED_BY_PEER || state == ss::ST_PROBLEM => format!(": reason {} {}", i.end_reason, scrub(&i.end_debug())),
                _ => String::new(),
            };
            crate::log!("net: Steam route {:#x} {} {} at {age}: {}{how}", c.handle, if c.incoming { "from" } else { "to" }, mask_steamid(c.remote), conn_state_label(state));
        }
        match state {
            ss::ST_CONNECTED => {
                let since = *c.connected_at.get_or_insert(now);
                if !c.announced && if c.incoming { hosting && ns == NS_ACTIVE } else { ns == NS_JOINING && !stopped } {
                    c.announced = true;
                    events.push((c.handle, c.remote, SOCK_CONNECTED));
                }
                if !c.ping_logged && now.wrapping_sub(since) >= 5000 {
                    c.ping_logged = true;
                    let relayed = info.is_some_and(|i| i.relayed());
                    if let Some(ms) = s.ping(c.conn) {
                        crate::log!("net: Steam route {:#x}: ping {ms} ms ({})", c.handle, if relayed { "relayed" } else { "direct" });
                    }
                }
            }
            ss::ST_CLOSED_BY_PEER | ss::ST_PROBLEM | ss::ST_NONE => {
                c.over = true;
                if c.announced {
                    events.push((c.handle, c.remote, if state == ss::ST_CLOSED_BY_PEER { SOCK_REMOTE_DISCONNECTED } else { SOCK_BROKEN }));
                } else {
                    c.done = true;
                    attempt_ended |= !c.incoming;
                }
            }
            _ => {}
        }
    }
    r.drop_conns(false, |c| c.done);
    if attempt_ended {
        r.attempt_over(now);
    }
}

/// Runs just before every SteamAPI_RunCallbacks of the game (about 1000 times a second).
pub unsafe fn tick() {
    let Some(c) = CFG.get() else { return };
    let _t = Slow::new("tick");
    let now = tick_count();
    let ns = net_state();
    let stopped = game_flag(STOP_ASKED);
    // (socket, SteamID, status) to tell the game, after ROUTE is let go.
    let mut events: Vec<(u32, u64, i32)> = Vec::new();
    {
        let mut guard = route();
        let r = &mut *guard;
        if ns != r.net_state {
            r.net_state = ns;
            r.state_since = now;
        }
        if c.steam_route && r.sockets.is_none() {
            open_sockets(r, now);
        }
        if ns != NS_JOINING || !stopped {
            r.cancel_sent = false;
        }
        if let Some(s) = r.sockets {
            if r.relay_status != 100 && now.wrapping_sub(r.last_relay_look) >= 250 {
                r.last_relay_look = now;
                let a = s.relay_status();
                if a != r.relay_status {
                    r.relay_status = a;
                    crate::log!("net: Steam route: relay network {}", ss::availability_label(a));
                }
            }
            if r.lobby != 0 {
                r.unwanted_since = None;
                if r.listen == 0 {
                    r.listen = s.listen(VPORT, c.socket_timeout_seconds.max(25), c.steam_route_test);
                    crate::log!("net: Steam route: {}", if r.listen != 0 { "open for players joining this lobby" } else { "could NOT open for this lobby" });
                    if r.listen == 0 {
                        r.listen = u32::MAX; // do not try again for this lobby
                    }
                }
            } else if r.listen == u32::MAX {
                r.listen = 0;
            } else if r.listen != 0 && now.wrapping_sub(*r.unwanted_since.get_or_insert(now)) >= LISTEN_LINGER_MS {
                s.close_listen(r.listen);
                r.listen = 0;
            }
            look_at_conns(r, s, now, ns, stopped, &mut events);
            // Nothing of ours outlives the game's own session.
            if ns == NS_IDLE && r.lobby == 0 && r.join.is_none() && now.wrapping_sub(r.state_since) >= IDLE_IS_OVER_MS {
                r.drop_conns(false, |_| true);
            }
        }
        if let Some(j) = &r.join {
            let (host, began) = (j.host, j.began);
            let view = JoinView {
                net_state: ns,
                cancelled: stopped,
                join_ms: now.wrapping_sub(began),
                state_ms: now.wrapping_sub(r.state_since),
                since_attempt_ms: j.attempt_ended.map(|t| now.wrapping_sub(t)),
                attempt_running: r.attempt_running(),
                delay_ms: if c.steam_route_test { 0 } else { c.steam_route_delay_seconds * 1000 },
            };
            match (join_step(&view), r.sockets) {
                (JoinStep::Connect, Some(s)) => {
                    let conn = s.connect(host, VPORT, c.socket_timeout_seconds.max(25), c.steam_route_test);
                    if conn == 0 {
                        crate::log!("net: Steam route: could not start a connection");
                        r.join.as_mut().unwrap().attempt_ended = Some(now);
                    } else {
                        let h = r.add(conn, host, false, now);
                        crate::log!("net: Steam route {h:#x}: connecting to host {} ({} into the join, relay network {})", mask_steamid(host), secs(view.join_ms), ss::availability_label(r.relay_status));
                    }
                }
                (JoinStep::Finish, _) => {
                    r.drop_conns(false, |c| !c.incoming && !c.in_use);
                    r.join = None;
                }
                (JoinStep::EndCancelled, _) => {
                    r.drop_conns(false, |c| !c.incoming && !c.in_use);
                    // A new join of the same host starts from zero.
                    r.join = None;
                }
                _ => {}
            }
        }
        if end_stopped_join(c.join_fix || c.steam_route, ns, stopped, r.cancel_sent) {
            r.cancel_sent = true;
            events.push((0, 0, SOCK_LOCAL_DISCONNECT));
        }
    }
    for (sock, remote, status) in events {
        queue_event(sock, remote, status);
    }
}

// ---- install -------------------------------------------------------------------------------------

unsafe fn check_sites(base: usize) -> Result<(), String> {
    let head = |at: usize, n: usize| core::slice::from_raw_parts((base + at) as *const u8, n);
    if head(QUEUE_EVENT, 6) != QUEUE_EVENT_HEAD {
        return Err("the game's socket event callback is different".into());
    }
    for (site, flag) in [(IS_HOST_WRITE, IS_HOST), (STOP_ASKED_WRITE, STOP_ASKED)] {
        let b = head(site, 7);
        let at = u32::from_le_bytes([b[2], b[3], b[4], b[5]]) as usize;
        if !(b[0] == 0xC6 && b[1] == 0x05 && at == base + flag && b[6] == 0) {
            return Err(format!("flag write at {site:#x} is {b:02x?}"));
        }
    }
    Ok(())
}

/// Hooks the game's socket event handler and, for the route, its ISteamNetworking wrappers.
/// All of it is checked first; on any difference nothing is changed.
pub unsafe fn install(exe: HMODULE, n: &NetConfig) -> Result<(), String> {
    let base = exe as usize;
    check_sites(base)?;
    let ctx = ((base + STEAM_CONTEXT) as u32).to_le_bytes();
    let push_ctx = [0x68, ctx[0], ctx[1], ctx[2], ctx[3]];
    let hooks: [(usize, [u8; 5], usize, &AtomicUsize); 7] = [
        (W_DESTROY_LISTEN, push_ctx, w_destroy_listen as *const () as usize, &O_DESTROY_LISTEN),
        (W_DESTROY, push_ctx, w_destroy as *const () as usize, &O_DESTROY),
        (W_AVAILABLE, push_ctx, w_available as *const () as usize, &O_AVAILABLE),
        (W_RETRIEVE, push_ctx, w_retrieve as *const () as usize, &O_RETRIEVE),
        (W_SEND, push_ctx, w_send as *const () as usize, &O_SEND),
        (W_INFO, push_ctx, w_info as *const () as usize, &O_INFO),
        (EVENT_HANDLER, EVENT_HANDLER_HEAD, on_event as *const () as usize, &O_EVENT),
    ];
    for (at, want, _, _) in &hooks {
        let have = core::slice::from_raw_parts((base + at) as *const u8, 5);
        if have != want {
            return Err(format!("code at {at:#x} is {have:02x?}"));
        }
    }
    BASE.store(base, Ordering::Relaxed);
    for (at, _, hook, orig) in &hooks {
        detour5(base + at, *hook, orig)?;
    }
    // Last: tick() and the join hooks do nothing until this is set.
    let _ = CFG.set(*n);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles() {
        assert!(is_route_handle(HANDLE_TAG | 1));
        for steam in [0u32, 0x4, 0x9D, 0x22_00A1, 0x20_00A3] {
            assert!(!is_route_handle(steam));
        }
        let mut r = route();
        let (a, b) = (r.new_handle(), r.new_handle());
        assert!(a != b && is_route_handle(a) && is_route_handle(b));
    }

    #[test]
    fn scrubbed_reasons() {
        assert_eq!(scrub("Application closed connection"), "Application closed connection");
        assert_eq!(scrub("peer 76561198000001234 at 10.0.0.12:27015\ngone, code 5003."), "peer # at # gone, code 5003.");
        assert_eq!(scrub("[2600:1700:ab12:3456::1]:27015 from [U:1:12345] failed"), "[#]:27015 from [U#] failed");
    }

    /// The host drops the route during the handshake: the next try must be possible.
    #[test]
    fn dropped_route_is_tried_again() {
        let mut r = Route { join: Some(Join { host: 7, began: 0, attempt_ended: None }), ..EMPTY };
        let h = r.add(1, 7, false, 0);
        r.conn(h).unwrap().in_use = true;
        assert!(r.attempt_running());
        r.mark_done(h, 9000);
        assert!(!r.attempt_running());
        assert!(r.conn(h).is_some_and(|c| c.done && !c.in_use));
        assert_eq!(r.join.as_ref().unwrap().attempt_ended, Some(9000));
        // A player leaving a hosted lobby is not a join attempt.
        r.join.as_mut().unwrap().attempt_ended = None;
        let h = r.add(2, 8, true, 0);
        r.mark_done(h, 9500);
        assert_eq!(r.join.as_ref().unwrap().attempt_ended, None);
    }

    #[test]
    fn event_layout() {
        assert_eq!(core::mem::size_of::<SocketEvent>(), 0x14);
        assert_eq!(core::mem::offset_of!(SocketEvent, status), 0x10);
    }

    /// Mapped copy of the real exe, as in net.rs. Skipped without NAPOLEON_EXE.
    #[test]
    fn hooks_fit_the_game_exe() {
        let Some(h) = crate::net::tests::map_game() else { return };
        unsafe {
            install(h, &NetConfig::default()).expect("install");
            for at in [EVENT_HANDLER, W_SEND, W_INFO, W_DESTROY, W_DESTROY_LISTEN, W_AVAILABLE, W_RETRIEVE] {
                assert_eq!(*((h as usize + at) as *const u8), 0xE9);
            }
            // The trampoline runs the replaced bytes, then goes back behind them.
            let t = O_EVENT.load(Ordering::Relaxed);
            assert_eq!(core::slice::from_raw_parts(t as *const u8, 5), EVENT_HANDLER_HEAD);
            let back = (t + 10).wrapping_add(*((t + 6) as *const i32) as usize);
            assert_eq!(back, h as usize + EVENT_HANDLER + 5);
            assert!(install(h, &NetConfig::default()).is_err(), "a second install must refuse");
        }
    }
}
