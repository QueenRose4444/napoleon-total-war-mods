//! napoleon-fixes: Napoleon: Total War window fixes, loaded as dinput8.dll from the game folder.
//!
//! - The game's Fullscreen becomes borderless fullscreen, so alt-tab no longer minimises the game
//!   (in fullscreen the game minimises itself on focus loss, and a minimised game skips its whole
//!   update, which stops a multiplayer battle for everyone).
//! - The game keeps updating while minimised.
//! - Windowed at the monitor's size becomes borderless.
//! - The mouse stays inside a borderless game while it is in front.
//! - Optional (experimental): a log of multiplayer joins, and settings for how the join connects.
//!
//! Only presentation (and, when turned on, the route a join takes) changes: no game data, so players
//! without it can still play with players with it.
//! Every real DirectInput call is passed to the system's dinput8.dll.

#![allow(clippy::missing_safety_doc)]

#[macro_use]
pub mod log;
pub mod config;
pub(crate) mod d3d;
mod ffi;
mod hooks;
mod iat;
mod net;
mod net_route;
mod net_rules;
mod sites;
mod state;
mod stall_watch;
mod stats;
mod steam_sockets;
mod window;

use core::ffi::c_void;
use ffi::*;
use std::path::PathBuf;
use std::sync::OnceLock;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn exe_path() -> PathBuf {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(0, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    PathBuf::from(String::from_utf16_lossy(&buf[..n]))
}

unsafe fn start() {
    let exe = exe_path();
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let (cfg, warnings) = config::load(&dir);
    let _ = state::CFG.set(cfg);
    if cfg.log {
        log::open(&dir);
    }
    // The game folder's name and the exe's file name only: the full path can hold the Windows
    // user name, and the log may be posted publicly.
    let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let file = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    log!("napoleon-fixes {VERSION} in {folder}\\{file}");
    for w in &warnings {
        log!("settings: {w}");
    }
    log!("settings: {cfg:?}");
    let name = exe.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if name != "napoleon.exe" {
        log!("not Napoleon.exe ({name}): no fixes, DirectInput only");
        return;
    }
    let base = GetModuleHandleW(core::ptr::null());
    sites::check_all(base);
    if !sites::per_frame_upkeep_ok() {
        state::CONVERT_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    hooks::install(base);
    d3d::install(base);
    net::install(base, &cfg.net, cfg.log);
    if cfg.debug_stats {
        stall_watch::start(base as usize);
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    const PROCESS_ATTACH: u32 = 1;
    const PROCESS_DETACH: u32 = 0;
    match reason {
        PROCESS_ATTACH => {
            DisableThreadLibraryCalls(module);
            start();
        }
        PROCESS_DETACH => {
            window::release_clip();
            // At process exit (reserved != null) other threads are gone, maybe mid-lock: leave
            // the log to the system rather than take its mutex.
            if _reserved.is_null() {
                log::close();
            }
        }
        _ => {}
    }
    1
}

// ---- dinput8.dll exports, forwarded to the real one in the system folder -------------------------

static REAL: OnceLock<HMODULE> = OnceLock::new();

fn real_dinput8() -> HMODULE {
    *REAL.get_or_init(|| unsafe {
        let mut buf = [0u16; 512];
        let n = GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) as usize;
        let path = format!("{}\\dinput8.dll", String::from_utf16_lossy(&buf[..n]));
        let h = LoadLibraryW(wide(&path).as_ptr());
        if h == 0 {
            log!("dinput8: could not load {path}");
        }
        h
    })
}

unsafe fn real_fn(name: &[u8]) -> *mut c_void {
    let h = real_dinput8();
    if h == 0 {
        return core::ptr::null_mut();
    }
    GetProcAddress(h, name.as_ptr())
}

const E_FAIL: i32 = 0x8000_4005u32 as i32;
const S_FALSE: i32 = 1;

#[no_mangle]
pub unsafe extern "system" fn DirectInput8Create(inst: isize, version: u32, riid: *const c_void, out: *mut *mut c_void, outer: *mut c_void) -> i32 {
    let f = real_fn(b"DirectInput8Create\0");
    if f.is_null() {
        return E_FAIL;
    }
    let f: unsafe extern "system" fn(isize, u32, *const c_void, *mut *mut c_void, *mut c_void) -> i32 = core::mem::transmute(f);
    f(inst, version, riid, out, outer)
}

#[no_mangle]
pub unsafe extern "system" fn DllCanUnloadNow() -> i32 {
    let f = real_fn(b"DllCanUnloadNow\0");
    if f.is_null() {
        return S_FALSE;
    }
    let f: unsafe extern "system" fn() -> i32 = core::mem::transmute(f);
    f()
}

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(clsid: *const c_void, riid: *const c_void, out: *mut *mut c_void) -> i32 {
    let f = real_fn(b"DllGetClassObject\0");
    if f.is_null() {
        return E_FAIL;
    }
    let f: unsafe extern "system" fn(*const c_void, *const c_void, *mut *mut c_void) -> i32 = core::mem::transmute(f);
    f(clsid, riid, out)
}

#[no_mangle]
pub unsafe extern "system" fn DllRegisterServer() -> i32 {
    let f = real_fn(b"DllRegisterServer\0");
    if f.is_null() {
        return E_FAIL;
    }
    let f: unsafe extern "system" fn() -> i32 = core::mem::transmute(f);
    f()
}

#[no_mangle]
pub unsafe extern "system" fn DllUnregisterServer() -> i32 {
    let f = real_fn(b"DllUnregisterServer\0");
    if f.is_null() {
        return E_FAIL;
    }
    let f: unsafe extern "system" fn() -> i32 = core::mem::transmute(f);
    f()
}
