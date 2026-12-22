//! What to do with each socket event of the game's multiplayer, as plain rules (no game memory,
//! no Steam), so they can be tested.
//!
//! The game's own handler (sub_449490) has a flaw while joining. It opens two sockets side by side
//! (Steam peer-to-peer and direct IP), and:
//! - when EITHER fails it drops the whole attempt, also the other socket that is still connecting
//!   (the direct IP one gives up after about 10 s, measured 2026-12-22, so a peer-to-peer
//!   connection that needs longer never gets through);
//! - a failure of a socket that is not part of the attempt (left over from an earlier one) counts;
//! - the abandoned sockets stay open, and if one connects later the game talks on the wrong one.

/// The game's net state (0x14964a0).
pub const NS_IDLE: u32 = 0;
pub const NS_JOINING: u32 = 2;
pub const NS_ACTIVE: u32 = 3;

/// Old Steam socket states (ESNetSocketState).
pub const SOCK_CONNECTED: i32 = 1;
pub const SOCK_LOCAL_DISCONNECT: i32 = 22;
pub const SOCK_REMOTE_DISCONNECTED: i32 = 24;
pub const SOCK_BROKEN: i32 = 25;

/// The states the game treats as "this socket is over".
pub fn is_over(status: i32) -> bool {
    (22..=25).contains(&status)
}

/// One event and the game state it arrives in.
#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub net_state: u32,
    /// This side hosts the lobby.
    pub host: bool,
    /// The game has asked to stop the join (its flag 0x146deb3).
    pub cancelled: bool,
    pub sock: u32,
    pub status: i32,
    /// The current attempt's two sockets (0 = none).
    pub p2p: u32,
    pub ip: u32,
    /// The socket is our own Steam route's connection to the host being joined.
    pub route: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The game's own handling.
    Pass,
    /// Nothing: the event is about a socket the game is not using any more.
    Ignore,
    /// Close that socket and nothing else.
    Close,
    /// One of the two join sockets is over, the other is still trying: close it, keep joining.
    HalfFailed,
    /// Join socket connected: close the other one, then the game's own handling.
    Won,
    /// Our route connected: close both of the game's sockets, put ours in their place, then the
    /// game's own handling.
    RouteWon,
    /// Our route connected in the moment between two attempts of the game: tell it again later.
    Later,
    /// The game gave up on the join: close everything, then the game's own handling.
    Cancel,
}

pub fn decide(e: &Event) -> Action {
    let ours = e.sock != 0 && (e.sock == e.p2p || e.sock == e.ip);
    match e.net_state {
        NS_JOINING if e.status == SOCK_CONNECTED => match (e.route, ours) {
            // Stopped in the same moment: no 10 s handshake for a join nobody wants any more.
            _ if e.cancelled => Action::Close,
            (true, _) => Action::RouteWon,
            (_, true) => Action::Won,
            _ => Action::Close,
        },
        NS_JOINING if is_over(e.status) => {
            let other = if e.sock == e.p2p { e.ip } else { e.p2p };
            if e.cancelled {
                Action::Cancel
            } else if e.route || !ours {
                Action::Ignore
            } else if other != 0 {
                Action::HalfFailed
            } else {
                Action::Pass
            }
        }
        NS_IDLE if e.status == SOCK_CONNECTED && e.route => Action::Later,
        NS_ACTIVE if !e.host && e.status == SOCK_CONNECTED && !ours => Action::Close,
        _ => Action::Pass,
    }
}

/// Whether to end a stopped join at once. Only with one of the fixes on: the game's own way is to
/// wait until one of its sockets fails, and without the fixes nothing would close the sockets.
pub fn end_stopped_join(fix: bool, net_state: u32, stopped: bool, already: bool) -> bool {
    fix && net_state == NS_JOINING && stopped && !already
}

/// What the Steam route does about a join, looked at many times a second.
#[derive(Clone, Copy, Debug)]
pub struct JoinView {
    pub net_state: u32,
    pub cancelled: bool,
    /// Milliseconds since the join began, and since the net state last changed.
    pub join_ms: u32,
    pub state_ms: u32,
    /// Milliseconds since the last route attempt ended (None: there was none yet).
    pub since_attempt_ms: Option<u32>,
    pub attempt_running: bool,
    pub delay_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinStep {
    Wait,
    /// Open a route connection to the host.
    Connect,
    /// The join is over (connected some other way, or stopped): drop the attempt.
    Finish,
    /// The game stopped the join but its state still says "joining": end it.
    EndCancelled,
}

/// The game goes idle for a frame between two attempts of the same join; longer means it is over.
pub const IDLE_IS_OVER_MS: u32 = 2000;
/// Pause between two route attempts.
pub const RETRY_MS: u32 = 1000;

pub fn join_step(v: &JoinView) -> JoinStep {
    match v.net_state {
        NS_JOINING if v.cancelled => JoinStep::EndCancelled,
        NS_JOINING => {
            let due = v.join_ms >= v.delay_ms && v.since_attempt_ms.map_or(true, |ms| ms >= RETRY_MS);
            if !v.attempt_running && due {
                JoinStep::Connect
            } else {
                JoinStep::Wait
            }
        }
        NS_IDLE if v.state_ms < IDLE_IS_OVER_MS => JoinStep::Wait,
        _ => JoinStep::Finish,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const E: Event = Event { net_state: NS_JOINING, host: false, cancelled: false, sock: 0xA2, status: 23, p2p: 0xA2, ip: 0xA3, route: false };

    #[test]
    fn direct_ip_timeout_does_not_end_the_join() {
        assert_eq!(decide(&Event { sock: 0xA3, ..E }), Action::HalfFailed);
        assert_eq!(decide(&E), Action::HalfFailed);
        // The last one failing is the game's own case: it opens a new pair.
        assert_eq!(decide(&Event { ip: 0, ..E }), Action::Pass);
        assert_eq!(decide(&Event { sock: 0xA3, p2p: 0, ..E }), Action::Pass);
    }

    #[test]
    fn connecting_after_the_stop_is_closed() {
        for sock in [0xA2, 0xA3, 0x9E] {
            assert_eq!(decide(&Event { sock, status: 1, cancelled: true, ..E }), Action::Close);
        }
        assert_eq!(decide(&Event { sock: 0xF1, status: 1, route: true, cancelled: true, ..E }), Action::Close);
    }

    #[test]
    fn left_over_sockets_do_not_count() {
        assert_eq!(decide(&Event { sock: 0x9E, ..E }), Action::Ignore);
        assert_eq!(decide(&Event { sock: 0x9E, status: 1, ..E }), Action::Close);
        assert_eq!(decide(&Event { sock: 0, ..E }), Action::Ignore);
        assert_eq!(decide(&Event { sock: 0, p2p: 0, ip: 0, ..E }), Action::Ignore);
    }

    #[test]
    fn first_connection_wins() {
        assert_eq!(decide(&Event { status: 1, ..E }), Action::Won);
        assert_eq!(decide(&Event { sock: 0xF1, status: 1, route: true, ..E }), Action::RouteWon);
        assert_eq!(decide(&Event { sock: 0xF1, status: 25, route: true, ..E }), Action::Ignore);
        assert_eq!(decide(&Event { sock: 0xF1, status: 1, route: true, net_state: NS_IDLE, ..E }), Action::Later);
        // A second one connecting after the join is through.
        assert_eq!(decide(&Event { sock: 0xF1, status: 1, route: true, net_state: NS_ACTIVE, ..E }), Action::Close);
        assert_eq!(decide(&Event { sock: 0xA3, status: 1, net_state: NS_ACTIVE, ..E }), Action::Pass);
    }

    #[test]
    fn cancelled_join_ends() {
        assert_eq!(decide(&Event { cancelled: true, sock: 0, status: 22, ..E }), Action::Cancel);
        assert_eq!(decide(&Event { cancelled: true, sock: 0xF1, status: 1, route: true, ..E }), Action::Close);
    }

    #[test]
    fn hosting_self_test_and_progress_are_the_games_own() {
        for status in [1, 23, 24] {
            assert_eq!(decide(&Event { host: true, net_state: NS_ACTIVE, sock: 0xB0, status, ..E }), Action::Pass);
            assert_eq!(decide(&Event { net_state: 4, sock: 0xB0, status, ..E }), Action::Pass);
        }
        assert_eq!(decide(&Event { status: 11, ..E }), Action::Pass);
        assert_eq!(decide(&Event { net_state: NS_ACTIVE, status: 24, ..E }), Action::Pass);
    }

    #[test]
    fn stopped_join_is_left_to_the_game_without_the_fixes() {
        assert!(!end_stopped_join(false, NS_JOINING, true, false));
        assert!(end_stopped_join(true, NS_JOINING, true, false));
        assert!(!end_stopped_join(true, NS_JOINING, true, true));
        assert!(!end_stopped_join(true, NS_JOINING, false, false));
        assert!(!end_stopped_join(true, NS_ACTIVE, true, false));
    }

    const V: JoinView = JoinView { net_state: NS_JOINING, cancelled: false, join_ms: 0, state_ms: 0, since_attempt_ms: None, attempt_running: false, delay_ms: 5000 };

    #[test]
    fn route_starts_after_the_delay_and_retries() {
        assert_eq!(join_step(&V), JoinStep::Wait);
        assert_eq!(join_step(&JoinView { join_ms: 5000, ..V }), JoinStep::Connect);
        assert_eq!(join_step(&JoinView { delay_ms: 0, ..V }), JoinStep::Connect);
        assert_eq!(join_step(&JoinView { join_ms: 9000, attempt_running: true, ..V }), JoinStep::Wait);
        assert_eq!(join_step(&JoinView { join_ms: 9000, since_attempt_ms: Some(200), ..V }), JoinStep::Wait);
        assert_eq!(join_step(&JoinView { join_ms: 9000, since_attempt_ms: Some(1000), ..V }), JoinStep::Connect);
    }

    #[test]
    fn route_survives_the_games_retry_but_not_the_end() {
        let idle = JoinView { net_state: NS_IDLE, join_ms: 12_000, attempt_running: true, ..V };
        assert_eq!(join_step(&JoinView { state_ms: 30, ..idle }), JoinStep::Wait);
        assert_eq!(join_step(&JoinView { state_ms: 2000, ..idle }), JoinStep::Finish);
        assert_eq!(join_step(&JoinView { net_state: NS_ACTIVE, ..idle }), JoinStep::Finish);
        assert_eq!(join_step(&JoinView { cancelled: true, attempt_running: true, ..V }), JoinStep::EndCancelled);
    }
}
