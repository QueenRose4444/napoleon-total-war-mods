//! napoleon-fixes.log next to the game, new at each launch. The logs of the last launches are kept in
//! napoleon-fixes-logs\\ (a failed join is often followed by a restart). Off when the ini says log = false.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

pub const NAME: &str = "napoleon-fixes.log";
pub const OLD_DIR: &str = "napoleon-fixes-logs";
const KEEP: usize = 10;

#[repr(C)]
#[derive(Default)]
struct SystemTime {
    year: u16,
    month: u16,
    weekday: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    ms: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(t: *mut SystemTime);
}

fn now() -> SystemTime {
    let mut t = SystemTime::default();
    unsafe { GetLocalTime(&mut t) };
    t
}

static LOG: Mutex<Option<File>> = Mutex::new(None);

/// The start time a log's first line gives ("log started 2026-12-22 16:30:00"), as a file name.
fn stamp_of(text: &str) -> Option<String> {
    let s = text.lines().next()?.strip_prefix("log started ")?.trim();
    let ok = s.len() == 19 && s.bytes().all(|b| b.is_ascii_digit() || b" -:".contains(&b));
    ok.then(|| s.replace(' ', "_").replace(':', "-"))
}

/// Moves the last launch's log into OLD_DIR and keeps the newest KEEP there.
fn keep_last(dir: &Path) {
    let log = dir.join(NAME);
    let Ok(bytes) = std::fs::read(&log) else { return };
    let stamp = stamp_of(&String::from_utf8_lossy(&bytes)).unwrap_or_else(|| "0000-older-version".into());
    let old = dir.join(OLD_DIR);
    let _ = std::fs::create_dir_all(&old);
    let _ = std::fs::rename(&log, old.join(format!("{stamp}.log")));
    let Ok(list) = std::fs::read_dir(&old) else { return };
    let mut names: Vec<_> = list.flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().ends_with(".log")).collect();
    names.sort();
    for n in names.iter().rev().skip(KEEP) {
        let _ = std::fs::remove_file(old.join(n));
    }
}

pub fn open(dir: &Path) {
    keep_last(dir);
    if let Ok(mut f) = File::create(dir.join(NAME)) {
        let t = now();
        let _ = writeln!(f, "log started {:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second);
        *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }
}

pub fn close() {
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn line(s: &str) {
    if let Some(f) = LOG.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        let t = now();
        let _ = writeln!(f, "{:02}:{:02}:{:02}.{:03} {s}", t.hour, t.minute, t.second, t.ms);
        let _ = f.flush();
    }
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::log::line(&format!($($t)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps() {
        assert_eq!(stamp_of("log started 2026-12-22 16:30:00\nx").as_deref(), Some("2026-12-22_16-30-00"));
        assert_eq!(stamp_of("napoleon-fixes 0.3.0 in x"), None);
        assert_eq!(stamp_of("log started ..\\..\\x:            "), None);
    }

    #[test]
    fn last_logs_are_kept() {
        let d = std::env::temp_dir().join(format!("napfix-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for i in 0..14 {
            std::fs::write(d.join(NAME), format!("log started 2026-12-22 16:30:{i:02}\nrun {i}\n")).unwrap();
            keep_last(&d);
        }
        let mut n: Vec<_> = std::fs::read_dir(d.join(OLD_DIR)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        n.sort();
        assert_eq!(n.len(), KEEP);
        assert_eq!((n[0].as_str(), n[9].as_str()), ("2026-12-22_16-30-04.log", "2026-12-22_16-30-13.log"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
