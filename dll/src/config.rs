//! napoleon-fixes.ini next to the game: every fix can be turned off. Written with defaults if missing.

use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// The game's Fullscreen mode becomes borderless fullscreen (a window the size of the monitor).
    pub fullscreen_as_borderless: bool,
    /// The game keeps running while its window is minimised.
    pub keep_running_minimised: bool,
    /// In Windowed mode, a window as big as the monitor loses its frame.
    pub borderless_windowed: bool,
    /// A borderless fullscreen game at a lower resolution than the monitor is stretched to fill it.
    pub stretch_to_monitor: bool,
    /// The mouse stays inside the game while it is the front window (edge scrolling on more monitors).
    pub confine_cursor: bool,
    /// Write napoleon-fixes.log next to the game.
    pub log: bool,
    /// Log frames presented every 2 s (for testing).
    pub debug_stats: bool,
    /// The [network] section: multiplayer connection logging and patches.
    pub net: NetConfig,
}

/// Multiplayer connection settings. The defaults are the game's own behaviour (plus the log).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetConfig {
    /// Log what a join is doing (socket states, direct or relayed, why it failed).
    /// Needs `log` on as well.
    pub net_log: bool,
    /// Least milliseconds between two rounds of Steam queries while a join socket is connecting.
    pub net_poll_ms: u32,
    /// Joining: allow Steam to relay the peer-to-peer join socket (and the host's loopback socket,
    /// which goes through the same game function).
    pub relay_join: bool,
    /// Hosting: allow Steam to relay connections to the listen socket.
    pub relay_host: bool,
    /// Seconds a join may take before "No response from host" (game: 15).
    pub join_window_seconds: u32,
    /// Seconds each connection socket may take to connect (game: 10).
    pub socket_timeout_seconds: u32,
    /// Joining: one failed socket does not end the join while the other is still trying.
    pub join_fix: bool,
    /// Join and host over Steam's newer networking (with Valve's relays) as well. Both players
    /// need it. Includes join_fix.
    pub steam_route: bool,
    /// Joining: seconds the game's own two sockets get before the Steam route is tried too.
    pub steam_route_delay_seconds: u32,
    /// Testing: joins use only the Steam route, and only relayed.
    pub steam_route_test: bool,
}

pub const NET_POLL_DEFAULT: u32 = 50;
pub const NET_POLL_RANGE: (u32, u32) = (10, 1000);
pub const JOIN_WINDOW_DEFAULT: u32 = 15;
pub const JOIN_WINDOW_RANGE: (u32, u32) = (5, 300);
pub const SOCKET_TIMEOUT_DEFAULT: u32 = 10;
pub const SOCKET_TIMEOUT_RANGE: (u32, u32) = (1, 120);
/// A good direct join took 4.3 s (measured 2026-12-22): it should win when it works.
pub const ROUTE_DELAY_DEFAULT: u32 = 5;
pub const ROUTE_DELAY_RANGE: (u32, u32) = (0, 60);

impl Default for NetConfig {
    fn default() -> Self {
        NetConfig {
            net_log: true,
            net_poll_ms: NET_POLL_DEFAULT,
            relay_join: false,
            relay_host: false,
            join_window_seconds: JOIN_WINDOW_DEFAULT,
            socket_timeout_seconds: SOCKET_TIMEOUT_DEFAULT,
            join_fix: false,
            steam_route: false,
            steam_route_delay_seconds: ROUTE_DELAY_DEFAULT,
            steam_route_test: false,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            fullscreen_as_borderless: true,
            keep_running_minimised: true,
            borderless_windowed: true,
            stretch_to_monitor: true,
            confine_cursor: true,
            log: true,
            debug_stats: false,
            net: NetConfig::default(),
        }
    }
}

pub const DEFAULT_INI: &str = "\
; napoleon-fixes settings. true or false, or a number where shown.
; Changes apply the next time the game starts.

[fixes]
; The game's Fullscreen mode becomes borderless fullscreen: alt-tab no longer minimises the
; game, so a multiplayer battle does not stop for everyone while you are tabbed out.
; false = the game's own (exclusive) fullscreen.
fullscreen_as_borderless = true

; The game keeps running while its window is minimised.
keep_running_minimised = true

; In Windowed mode, pick your monitor's resolution and the window loses its frame
; (borderless fullscreen without touching the Fullscreen setting). Smaller sizes stay normal windows.
borderless_windowed = true

; Borderless fullscreen at a lower resolution than the monitor is stretched to fill the monitor.
stretch_to_monitor = true

; Keep the mouse inside the game while it is the front window, so edge scrolling works with
; more than one monitor. It is let go as soon as you alt-tab.
confine_cursor = true

; Write napoleon-fixes.log next to the game (what was fixed, and anything that failed).
log = true

; Testing only: log how many frames the game draws every 2 seconds.
debug_stats = false

[network]
; Multiplayer connection settings. EXPERIMENTAL and untested: they are here to find out why a
; join fails with \"No response from host\"; they are not known to fix it yet.
; The defaults are the game's own behaviour.

; Log what a multiplayer join is doing to napoleon-fixes.log: the connection state, whether
; Steam connected directly or through its relay, and why a join failed (the game itself only
; says \"No response from host\"). Steam IDs and IP addresses are shortened in the log, so it
; can be posted in a bug report. Needs log = true as well.
net_log = true

; How often, in milliseconds, net_log asks Steam about a join that is still connecting.
; A connection that has settled (connected or ended) is asked at most every 250 ms. 10 to 1000.
net_poll_ms = 50

; Relay: Steam may route the connection through its own servers when the two PCs cannot
; connect to each other directly. Only the route changes, not the game data. A relayed game
; may have a little more lag. The game turns relay off.
; relay_join = true turns it on for the connection when you join someone's game. It also
; turns it on for the host's own connection to itself when you host (the game uses the same
; code for both).
; UNTESTED: whether a host without this accepts a relayed join, and whether the host also
; needs relay_host.
relay_join = false

; relay_host = true turns relay on for the games you host (the connection other players join).
; UNTESTED, like relay_join.
relay_host = false

; Seconds a join may take to connect before the game gives up with \"No response from host\".
; The game's own value is 15. 5 to 300.
join_window_seconds = 15

; Seconds each connection attempt may take inside that time (the game tries Steam
; peer-to-peer and a direct IP connection side by side). The game's own value is 10. 1 to 120.
socket_timeout_seconds = 10

; The game tries two ways to connect at once and gives up on both as soon as one fails (its
; direct connection fails after about 10 seconds). join_fix = true lets the other one go on.
join_fix = false

; steam_route = true: when you join, also connect over Steam's newer networking, which can go
; through Steam's own servers, so neither player's router has to let the other one in. When you
; host, players who have this too can join you that way. BOTH players need it; with anyone else
; the game connects as it always did. Turns join_fix on as well. Set join_window_seconds to 40
; with it, so there is time for it.
steam_route = false

; Seconds the game's own two ways get before the Steam route is tried as well. 0 to 60.
steam_route_delay_seconds = 5

; Testing only: joins use nothing but the Steam route, and only through Steam's servers.
steam_route_test = false
";

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// A whole-number setting, clamped to its range. None (and a warning) if it is not a number.
fn parse_number(k: &str, v: &str, (lo, hi): (u32, u32), warnings: &mut Vec<String>) -> Option<u32> {
    let Ok(n) = v.trim().parse::<i64>() else {
        warnings.push(format!("{k}: not a number: {}", v.trim()));
        return None;
    };
    let c = n.clamp(lo as i64, hi as i64) as u32;
    if c as i64 != n {
        warnings.push(format!("{k}: {n} is outside {lo} to {hi}: using {c}"));
    }
    Some(c)
}

/// Parses ini text over the defaults. Unknown keys and bad values are reported, not fatal.
pub fn parse(text: &str) -> (Config, Vec<String>) {
    let mut c = Config::default();
    let mut warnings = Vec::new();
    for raw in text.lines() {
        let line = raw.split(';').next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('[') || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            warnings.push(format!("ignored line: {raw}"));
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        match k.as_str() {
            "join_window_seconds" => {
                if let Some(n) = parse_number(&k, v, JOIN_WINDOW_RANGE, &mut warnings) {
                    c.net.join_window_seconds = n;
                }
                continue;
            }
            "steam_route_delay_seconds" => {
                if let Some(n) = parse_number(&k, v, ROUTE_DELAY_RANGE, &mut warnings) {
                    c.net.steam_route_delay_seconds = n;
                }
                continue;
            }
            "net_poll_ms" => {
                if let Some(n) = parse_number(&k, v, NET_POLL_RANGE, &mut warnings) {
                    c.net.net_poll_ms = n;
                }
                continue;
            }
            "socket_timeout_seconds" => {
                if let Some(n) = parse_number(&k, v, SOCKET_TIMEOUT_RANGE, &mut warnings) {
                    c.net.socket_timeout_seconds = n;
                }
                continue;
            }
            _ => {}
        }
        let Some(b) = parse_bool(v) else {
            warnings.push(format!("{k}: not true/false: {}", v.trim()));
            continue;
        };
        match k.as_str() {
            "fullscreen_as_borderless" => c.fullscreen_as_borderless = b,
            "keep_running_minimised" | "keep_running_minimized" => c.keep_running_minimised = b,
            "borderless_windowed" => c.borderless_windowed = b,
            "stretch_to_monitor" => c.stretch_to_monitor = b,
            "confine_cursor" => c.confine_cursor = b,
            "log" => c.log = b,
            "debug_stats" => c.debug_stats = b,
            "net_log" => c.net.net_log = b,
            "relay_join" => c.net.relay_join = b,
            "relay_host" => c.net.relay_host = b,
            "join_fix" => c.net.join_fix = b,
            "steam_route" => c.net.steam_route = b,
            "steam_route_test" => c.net.steam_route_test = b,
            _ => warnings.push(format!("unknown setting: {k}")),
        }
    }
    (c, warnings)
}

/// Reads the ini beside the game, creating it with the defaults when it is missing.
pub fn load(dir: &Path) -> (Config, Vec<String>) {
    let path = dir.join("napoleon-fixes.ini");
    match std::fs::read_to_string(&path) {
        Ok(t) => parse(&t),
        Err(_) => {
            let _ = std::fs::write(&path, DEFAULT_INI.replace('\n', "\r\n"));
            (Config::default(), vec!["napoleon-fixes.ini was missing: wrote the defaults".into()])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_ini_parses_to_defaults() {
        let (c, w) = parse(DEFAULT_INI);
        assert!(w.is_empty(), "{w:?}");
        let d = Config::default();
        assert_eq!(c.fullscreen_as_borderless, d.fullscreen_as_borderless);
        assert_eq!(c.confine_cursor, d.confine_cursor);
        assert_eq!(c.net, d.net);
    }

    #[test]
    fn network_defaults_are_the_games_own() {
        let n = Config::default().net;
        assert!(n.net_log);
        assert_eq!(n.net_poll_ms, 50);
        assert!(!n.relay_join);
        assert!(!n.relay_host);
        assert_eq!(n.join_window_seconds, 15);
        assert_eq!(n.socket_timeout_seconds, 10);
        assert!(!n.join_fix && !n.steam_route && !n.steam_route_test);
    }

    #[test]
    fn steam_route_values() {
        let (c, w) = parse("join_fix = true\nsteam_route = on\nsteam_route_delay_seconds = 90\nsteam_route_test = true\n");
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(c.net.join_fix && c.net.steam_route && c.net.steam_route_test);
        assert_eq!(c.net.steam_route_delay_seconds, 60);
    }

    #[test]
    fn old_ini_without_network_section_keeps_network_defaults() {
        let (c, w) = parse("[fixes]\nconfine_cursor = false\nlog = true\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.net, NetConfig::default());
    }

    #[test]
    fn network_values() {
        let (c, w) = parse(
            "[network]\nnet_log = false\nrelay_join = true\nrelay_host = yes\njoin_window_seconds = 40 ; longer\nsocket_timeout_seconds=25\n",
        );
        assert!(w.is_empty(), "{w:?}");
        assert!(!c.net.net_log);
        assert!(c.net.relay_join);
        assert!(c.net.relay_host);
        assert_eq!(c.net.join_window_seconds, 40);
        assert_eq!(c.net.socket_timeout_seconds, 25);
    }

    #[test]
    fn network_numbers_are_clamped() {
        let (c, w) = parse("join_window_seconds = 2\nsocket_timeout_seconds = 500\n");
        assert_eq!(c.net.join_window_seconds, 5);
        assert_eq!(c.net.socket_timeout_seconds, 120);
        assert_eq!(w.len(), 2, "{w:?}");
        let (c, _) = parse("join_window_seconds = 1000\nsocket_timeout_seconds = -3\n");
        assert_eq!(c.net.join_window_seconds, 300);
        assert_eq!(c.net.socket_timeout_seconds, 1);
        let (c, w) = parse("join_window_seconds = 300\nsocket_timeout_seconds = 1\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!((c.net.join_window_seconds, c.net.socket_timeout_seconds), (300, 1));
    }

    #[test]
    fn net_poll_ms_parsed_and_clamped() {
        let (c, w) = parse("[network]\nnet_poll_ms = 100\n");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.net.net_poll_ms, 100);
        let (c, w) = parse("net_poll_ms = 1\n");
        assert_eq!(c.net.net_poll_ms, 10);
        assert_eq!(w.len(), 1, "{w:?}");
        let (c, w) = parse("net_poll_ms = 5000\n");
        assert_eq!(c.net.net_poll_ms, 1000);
        assert_eq!(w.len(), 1, "{w:?}");
        let (c, w) = parse("net_poll_ms = 10\n");
        assert!(w.is_empty() && c.net.net_poll_ms == 10, "{w:?}");
        let (c, w) = parse("net_poll_ms = fast\n");
        assert_eq!(c.net.net_poll_ms, 50);
        assert_eq!(w.len(), 1, "{w:?}");
    }

    #[test]
    fn bad_network_values_keep_defaults() {
        let (c, w) = parse("join_window_seconds = soon\nsocket_timeout_seconds = 2.5\nrelay_join = maybe\n");
        assert_eq!(c.net, NetConfig::default());
        assert_eq!(w.len(), 3, "{w:?}");
    }

    #[test]
    fn shipped_ini_matches_defaults() {
        let shipped = include_str!("../napoleon-fixes.ini").replace("\r\n", "\n");
        assert_eq!(shipped, DEFAULT_INI, "napoleon-fixes.ini differs from DEFAULT_INI");
    }

    #[test]
    fn values_and_warnings() {
        let (c, w) = parse("[fixes]\nconfine_cursor = false ; off\nstretch_to_monitor=No\nfoo=true\nlog=maybe\n");
        assert!(!c.confine_cursor);
        assert!(!c.stretch_to_monitor);
        assert!(c.log);
        assert_eq!(w.len(), 2);
    }
}
