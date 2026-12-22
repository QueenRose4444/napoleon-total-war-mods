//! Checks that Steam's relay networking works from the game's own steam_api.dll, without the game:
//! this process listens and connects to its own SteamID over the relay, then sends messages both ways.
//! Needs Steam running and logged in, and the game NOT running. Opens no window.
//!   relay_check <folder with the game's steam_api.dll> [direct]
//! "direct" also allows direct routes (default: relay only).

#[allow(dead_code)]
#[path = "../src/steam_sockets.rs"]
mod steam_sockets;
use steam_sockets::*;

use core::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(m: isize, name: *const u8) -> *mut c_void;
}

static EVENTS: Mutex<Vec<(u32, i32, u32, u64)>> = Mutex::new(Vec::new());
unsafe fn on_change(c: &StatusChanged) {
    EVENTS.lock().unwrap().push((c.conn, c.info.state, c.info.listen, c.info.remote.steam_id()));
}

fn main() {
    let dir = std::env::args().nth(1).expect("folder with steam_api.dll");
    let relay_only = std::env::args().nth(2).as_deref() != Some("direct");
    std::env::set_var("SteamAppId", "34030");
    std::env::set_var("SteamGameId", "34030");
    let path: Vec<u16> = format!("{dir}\\steam_api.dll").encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = LoadLibraryW(path.as_ptr());
        assert!(h != 0, "could not load steam_api.dll");
        let ex = |n: &[u8]| GetProcAddress(h, n.as_ptr());
        let init: unsafe extern "C" fn() -> u8 = core::mem::transmute(ex(b"SteamAPI_Init\0"));
        assert!(init() != 0, "SteamAPI_Init failed");
        let run: unsafe extern "C" fn() = core::mem::transmute(ex(b"SteamAPI_RunCallbacks\0"));
        let shutdown: unsafe extern "C" fn() = core::mem::transmute(ex(b"SteamAPI_Shutdown\0"));
        let user: unsafe extern "C" fn() -> *mut c_void = core::mem::transmute(ex(b"SteamAPI_GetHSteamUser\0"));
        let _ = user();
        // Own SteamID: ISteamUser (SteamUser019) slot 2 returns it through a hidden pointer.
        let create: unsafe extern "C" fn(*const u8) -> *mut c_void = core::mem::transmute(ex(b"SteamInternal_CreateInterface\0"));
        let client = create(b"SteamClient017\0".as_ptr());
        let generic: unsafe extern "C" fn(*mut c_void, i32, i32, *const u8) -> *mut c_void = core::mem::transmute(ex(b"SteamAPI_ISteamClient_GetISteamGenericInterface\0"));
        let pipe: unsafe extern "C" fn() -> i32 = core::mem::transmute(ex(b"SteamAPI_GetHSteamPipe\0"));
        let huser: unsafe extern "C" fn() -> i32 = core::mem::transmute(ex(b"SteamAPI_GetHSteamUser\0"));
        let su = generic(client, huser(), pipe(), b"SteamUser019\0".as_ptr());
        assert!(!su.is_null(), "no SteamUser019");
        let get_id: unsafe extern "C" fn(*mut c_void) -> u64 = core::mem::transmute(ex(b"SteamAPI_ISteamUser_GetSteamID\0"));
        let me = get_id(su);
        println!("own id ends {:04}", me % 10_000);

        let s = Sockets::open(ex).expect("interfaces");
        println!("interfaces: ok");
        on_status_changed(ex(b"SteamAPI_RegisterCallback\0"), on_change);
        let t0 = Instant::now();
        s.init_relay();
        let mut last = i32::MIN;
        while t0.elapsed() < Duration::from_secs(20) {
            run();
            let a = s.relay_status();
            if a != last {
                println!("{:.1} s: relay network {a} ({})", t0.elapsed().as_secs_f32(), availability_label(a));
                last = a;
            }
            if a == 100 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let listen = s.listen(34, 25, relay_only);
        let t1 = Instant::now();
        let out = s.connect(me, 34, 25, relay_only);
        println!("listen {listen:#x}, connect {out:#x}, relay_only {relay_only}");
        let (mut inc, mut sent, mut got_host, mut got_client) = (0u32, false, 0, 0);
        let (mut out_ok, mut inc_ok) = (false, false);
        while t1.elapsed() < Duration::from_secs(30) {
            run();
            for (c, st, l, id) in std::mem::take(&mut *EVENTS.lock().unwrap()) {
                println!("{:.2} s: {} {c:#x} -> {st} ({}) listen {l:#x} from …{:04}", t1.elapsed().as_secs_f32(), if c == out { "client" } else { "host" }, conn_state_label(st), id % 10_000);
                if st == ST_CONNECTING && l != 0 && l == listen {
                    inc = c;
                    println!("  accept -> {}", s.accept(c));
                }
                if st == ST_CONNECTED {
                    if c == out { out_ok = true } else { inc_ok = true }
                }
                if st == ST_PROBLEM || st == ST_CLOSED_BY_PEER {
                    if let Some(i) = s.info(c) {
                        println!("  reason {} {}", i.end_reason, i.end_debug());
                    }
                }
            }
            if out_ok && inc_ok && !sent {
                sent = true;
                for n in 0..20u8 {
                    let m = vec![n; 1509];
                    assert!(s.send(out, m.as_ptr(), m.len() as u32, false));
                    assert!(s.send(inc, m.as_ptr(), 0x44, true));
                }
            }
            if sent {
                while let Some(m) = s.receive(inc) { assert_eq!(m.len(), 1509); got_host += 1; }
                while let Some(m) = s.receive(out) { assert_eq!(m.len(), 0x44); got_client += 1; }
                if got_host == 20 && got_client == 20 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        for (n, c) in [("client", out), ("host", inc)] {
            if let Some(i) = s.info(c) {
                println!("{n}: state {} relayed {} relay '{}' flags {}", i.state, i.relayed(), i.relay_code(), i.flags);
            }
        }
        println!("messages: host got {got_host}/20 (1509 bytes, unreliable), client got {got_client}/20 (68 bytes, reliable), {:.2} s", t1.elapsed().as_secs_f32());
        s.close(out, false);
        s.close(inc, false);
        s.close_listen(listen);
        shutdown();
        println!("{}", if got_host >= 19 && got_client == 20 { "CONNECTION OK" } else { "CONNECTION FAILED" });
    }
}
