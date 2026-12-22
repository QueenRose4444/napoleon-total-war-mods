//! Checks Steam's relay networking through the game's own steam_api.dll, without the game.
//! Needs Steam running and logged in, and the game NOT running. Opens no window.
//!   relay_check <folder with steam_api.dll> self          listen and connect to itself (Steam
//!                                                         short-cuts this: no relay is used)
//!   relay_check <folder> host <id file>                   writes its SteamID to the file, waits for one player
//!   relay_check <folder> join <id file>                   joins the SteamID in the file
//! Options after that: "direct" (allow direct routes; default is relay only), "app=480" (default 34030).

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

const VPORT: i32 = 180;
const N: usize = 300;

static INCOMING: Mutex<Vec<(u32, u32, u64)>> = Mutex::new(Vec::new());
unsafe fn on_change(c: &StatusChanged) {
    if c.info.state == ST_CONNECTING && c.info.listen != 0 {
        INCOMING.lock().unwrap().push((c.conn, c.info.listen, c.info.remote.steam_id()));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (dir, mode) = (&args[1], args[2].as_str());
    let relay_only = !args.iter().any(|a| a == "direct");
    let app = args.iter().find_map(|a| a.strip_prefix("app=")).unwrap_or("34030");
    std::env::set_var("SteamAppId", app);
    std::env::set_var("SteamGameId", app);
    let path: Vec<u16> = format!("{dir}\\steam_api.dll").encode_utf16().chain(Some(0)).collect();
    let (host, join) = (mode != "join", mode != "host");
    unsafe {
        let h = LoadLibraryW(path.as_ptr());
        assert!(h != 0, "could not load steam_api.dll");
        let ex = |n: &[u8]| GetProcAddress(h, n.as_ptr());
        let init: unsafe extern "C" fn() -> u8 = core::mem::transmute(ex(b"SteamAPI_Init\0"));
        assert!(init() != 0, "SteamAPI_Init failed");
        let run: unsafe extern "C" fn() = core::mem::transmute(ex(b"SteamAPI_RunCallbacks\0"));
        let shutdown: unsafe extern "C" fn() = core::mem::transmute(ex(b"SteamAPI_Shutdown\0"));
        let create: unsafe extern "C" fn(*const u8) -> *mut c_void = core::mem::transmute(ex(b"SteamInternal_CreateInterface\0"));
        let generic: unsafe extern "C" fn(*mut c_void, i32, i32, *const u8) -> *mut c_void = core::mem::transmute(ex(b"SteamAPI_ISteamClient_GetISteamGenericInterface\0"));
        let pipe: unsafe extern "C" fn() -> i32 = core::mem::transmute(ex(b"SteamAPI_GetHSteamPipe\0"));
        let user: unsafe extern "C" fn() -> i32 = core::mem::transmute(ex(b"SteamAPI_GetHSteamUser\0"));
        let get_id: unsafe extern "C" fn(*mut c_void) -> u64 = core::mem::transmute(ex(b"SteamAPI_ISteamUser_GetSteamID\0"));
        let me = get_id(generic(create(b"SteamClient017\0".as_ptr()), user(), pipe(), b"SteamUser019\0".as_ptr()));
        println!("{mode}: app {app}, own id ends {:04}, relay only {relay_only}", me % 10_000);

        let s = Sockets::open(ex).expect("interfaces");
        on_status_changed(ex(b"SteamAPI_RegisterCallback\0"), on_change);
        let t0 = Instant::now();
        s.init_relay();
        s.init_auth();
        let mut last = (0, 0);
        while t0.elapsed() < Duration::from_secs(25) && last != (100, 100) {
            run();
            let a = (s.relay_status(), s.auth_status());
            if a != last {
                println!("{:.1} s: relay network {}, certificate {}", t0.elapsed().as_secs_f32(), availability_label(a.0), availability_label(a.1));
                last = a;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let listen = if host { s.listen(VPORT, 25, relay_only) } else { 0 };
        if mode == "host" {
            std::fs::write(&args[3], me.to_string()).unwrap();
        }
        let target = if mode == "join" { std::fs::read_to_string(&args[3]).unwrap().trim().parse().unwrap() } else { me };
        let t1 = Instant::now();
        let mut conns: Vec<(&str, u32, i32)> = Vec::new();
        if join {
            conns.push(("joiner", s.connect(target, VPORT, 25, relay_only), 0));
        }
        let (mut sent, mut got, mut ready_at) = (0, 0, None);
        let limit = Duration::from_secs(if mode == "host" { 90 } else { 40 });
        while t1.elapsed() < limit {
            run();
            for (c, l, id) in std::mem::take(&mut *INCOMING.lock().unwrap()) {
                if l == listen {
                    println!("{:.2} s: …{:04} wants in, accept -> {}", t1.elapsed().as_secs_f32(), id % 10_000, s.accept(c));
                    conns.push(("host", c, 0));
                }
            }
            for (who, c, st) in conns.iter_mut() {
                let Some(i) = s.info(*c) else { continue };
                if i.state != *st {
                    *st = i.state;
                    println!("{:.2} s: {who} side {} (relayed {}, relay '{}') {} {}", t1.elapsed().as_secs_f32(), conn_state_label(i.state), i.relayed(), i.relay_code(), i.end_reason, i.end_debug());
                }
            }
            let up = !conns.is_empty() && conns.iter().all(|c| c.2 == ST_CONNECTED) && conns.len() == if mode == "self" { 2 } else { 1 };
            if up {
                let at = *ready_at.get_or_insert(Instant::now());
                // The size and kind the game sends: up to 1509 bytes, unreliable, about 60 a second.
                if sent < N && at.elapsed().as_millis() as usize / 16 > sent {
                    let m = vec![sent as u8; 1509];
                    for c in &conns {
                        s.send(c.1, m.as_ptr(), m.len() as u32, false);
                    }
                    sent += 1;
                }
                for c in &conns {
                    while let Some(m) = s.receive(c.1) {
                        assert_eq!(m.len(), 1509);
                        got += 1;
                    }
                }
                if at.elapsed() > Duration::from_secs(8) {
                    break;
                }
            } else if ready_at.is_some() || conns.iter().any(|c| c.2 > ST_CONNECTED) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let want = N * conns.len();
        for (who, c, _) in &conns {
            println!("{who}: ping {:?} ms", s.ping(*c));
            s.close(*c, true);
        }
        println!("messages: sent {sent}, got {got} of {want}");
        let until = Instant::now();
        while until.elapsed() < Duration::from_millis(500) {
            run();
            std::thread::sleep(Duration::from_millis(10));
        }
        if listen != 0 {
            s.close_listen(listen);
        }
        shutdown();
        println!("{}", if want > 0 && got * 100 >= want * 97 { "CONNECTION OK" } else { "CONNECTION FAILED" });
    }
}
