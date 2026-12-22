//! debug_stats only: finds out what the game's main thread waits for when the game stands still.
//! A helper thread looks at the main thread every 50 ms; when it has been in the same place for
//! STALL_MS, the call chain is logged, and again how long it lasted.

use crate::ffi::HMODULE;
use core::ffi::c_void;

const LOOK_MS: u32 = 50;
const STALL_MS: u32 = 400;
/// The preferred base of Napoleon.exe: addresses are logged as they are in a disassembler.
const EXE_BASE: usize = 0x40_0000;

const THREAD_ACCESS: u32 = 0x2 | 0x8 | 0x40; // SUSPEND_RESUME, GET_CONTEXT, QUERY_INFORMATION
const CONTEXT_CONTROL: u32 = 0x1_0001;
const CTX_SIZE: usize = 716;
const CTX_EIP: usize = 184;
const CTX_ESP: usize = 196;

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcess() -> isize;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> isize;
    fn SuspendThread(h: isize) -> u32;
    fn ResumeThread(h: isize) -> u32;
    fn GetThreadContext(h: isize, ctx: *mut c_void) -> i32;
    fn ReadProcessMemory(p: isize, from: *const c_void, to: *mut c_void, n: usize, got: *mut usize) -> i32;
    fn GetModuleFileNameW(m: HMODULE, buf: *mut u16, n: u32) -> u32;
    fn GetModuleHandleExW(flags: u32, addr: *const u16, out: *mut HMODULE) -> i32;
}

#[repr(C, align(16))]
struct Ctx([u8; CTX_SIZE]);

unsafe fn read(at: usize, to: &mut [u8]) -> usize {
    let mut got = 0;
    ReadProcessMemory(GetCurrentProcess(), at as *const c_void, to.as_mut_ptr() as *mut c_void, to.len(), &mut got);
    got
}

/// "module+offset"; the game's own addresses as in a disassembler.
unsafe fn name(at: usize, exe: usize) -> Option<String> {
    let mut m: HMODULE = 0;
    // By address, without taking a reference.
    if GetModuleHandleExW(0x4 | 0x2, at as *const u16, &mut m) == 0 || m == 0 {
        return None;
    }
    if m as usize == exe {
        return Some(format!("{:#x}", at - exe + EXE_BASE));
    }
    let mut b = [0u16; 260];
    let n = GetModuleFileNameW(m, b.as_mut_ptr(), 260) as usize;
    let path = String::from_utf16_lossy(&b[..n]);
    Some(format!("{}+{:#x}", path.rsplit(['\\', '/']).next().unwrap_or(""), at - m as usize))
}

/// Whether the bytes before `at` are a call: only then is a stack value a return address.
unsafe fn after_call(at: usize) -> bool {
    let mut b = [0u8; 7];
    if at < 0x1_0000 || read(at - 7, &mut b) != 7 {
        return false;
    }
    b[2] == 0xE8 || (b[5] == 0xFF && b[6] & 0x38 == 0x10) || (b[4] == 0xFF && b[5] & 0xF8 == 0x50) || (b[1] == 0xFF && b[2] & 0x38 == 0x10) || (b[0] == 0xFF && b[1] == 0x14)
}

unsafe fn chain(eip: usize, stack: &[u8], exe: usize) -> String {
    let mut out = vec![name(eip, exe).unwrap_or_else(|| format!("{eip:#x}"))];
    for w in stack.chunks_exact(4) {
        let v = u32::from_le_bytes([w[0], w[1], w[2], w[3]]) as usize;
        if out.len() < 28 && after_call(v) {
            out.extend(name(v, exe));
        }
    }
    out.join(" < ")
}

unsafe fn watch(thread: isize, exe: usize) {
    let mut last = (0usize, 0usize);
    let mut same = 0u32;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(LOOK_MS as u64));
        let mut ctx = Ctx([0; CTX_SIZE]);
        ctx.0[..4].copy_from_slice(&CONTEXT_CONTROL.to_le_bytes());
        let mut stack = vec![0u8; 6000];
        // No allocation or lock between suspend and resume: the main thread may hold them.
        if SuspendThread(thread) == u32::MAX {
            return;
        }
        let ok = GetThreadContext(thread, ctx.0.as_mut_ptr() as *mut c_void) != 0;
        let at = |i: usize| u32::from_le_bytes([ctx.0[i], ctx.0[i + 1], ctx.0[i + 2], ctx.0[i + 3]]) as usize;
        let here = (at(CTX_EIP), at(CTX_ESP));
        let n = if ok { read(here.1, &mut stack) } else { 0 };
        ResumeThread(thread);
        if !ok {
            continue;
        }
        if here == last {
            same += LOOK_MS;
            if same == STALL_MS {
                crate::log!("stall: main thread in one place for {STALL_MS} ms: {}", chain(here.0, &stack[..n], exe));
            }
        } else {
            if same >= STALL_MS {
                crate::log!("stall: over after about {same} ms");
            }
            last = here;
            same = 0;
        }
    }
}

/// Call on the main thread.
pub unsafe fn start(exe: usize) {
    let h = OpenThread(THREAD_ACCESS, 0, GetCurrentThreadId());
    if h != 0 {
        let on = std::thread::Builder::new().spawn(move || watch(h, exe)).is_ok();
        crate::log!("stall watch: {} (debug_stats)", if on { "on" } else { "could not start" });
    }
}
