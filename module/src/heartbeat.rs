use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use protocol::epoch_secs;

use crate::{CONNECTED, LAST_DAEMON_HEARTBEAT, NET, PLAYER_COUNT};

/// How often to check for player presence while idle (seconds).
const POLL_INTERVAL_SECS: u64 = 5;

/// Heartbeat send interval during normal operation (seconds).
const HEARTBEAT_INTERVAL_SECS: u64 = 60;

/// Heartbeat send interval during reconnect mode (seconds).
const RECONNECT_INTERVAL_SECS: u64 = 30;

/// If no daemon heartbeat arrives within this window we consider it offline.
const DAEMON_TIMEOUT_SECS: i64 = 90;

/// After being disconnected this long, switch to aggressive reconnect cadence.
const RECONNECT_GRACE_SECS: i64 = 120;

// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// No players on the server — not registered with the daemon.
    Idle,
    /// Registered and daemon is responding.
    Connected,
    /// Daemon stopped responding, still within grace period.
    Grace,
    /// Daemon unresponsive past grace period — aggressive heartbeat cadence.
    Reconnecting,
}

struct Handle {
    running: Arc<std::sync::atomic::AtomicBool>,
    thread: thread::JoinHandle<()>,
}

static HANDLE: LazyLock<Mutex<Option<Handle>>> = LazyLock::new(|| Mutex::new(None));

// -- Public API -------------------------------------------------------------

pub(crate) fn start() {
    stop();

    let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let running_clone = running.clone();

    let thread = thread::spawn(move || run(running_clone));
    *HANDLE.lock().unwrap() = Some(Handle { running, thread });
}

pub(crate) fn stop() {
    if let Some(handle) = HANDLE.lock().unwrap().take() {
        handle.running.store(false, Ordering::Relaxed);
        let _ = handle.thread.join();
    }
}

// -- Thread main ------------------------------------------------------------

fn run(running: Arc<std::sync::atomic::AtomicBool>) {
    let heartbeat_pkt = protocol::build_header(protocol::PacketType::Heartbeat);
    let disconnect_pkt = protocol::build_header(protocol::PacketType::Disconnect);

    let mut state = State::Idle;
    let mut secs_since_heartbeat: u64 = 0;

    CONNECTED.store(false, Ordering::Relaxed);

    while running.load(Ordering::Relaxed) {
        // Sleep longer while idle — no need for 1 s granularity without players.
        let sleep_secs = if state == State::Idle { POLL_INTERVAL_SECS } else { 1 };
        for _ in 0..sleep_secs {
            if !running.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }

        let has_players = PLAYER_COUNT.load(Ordering::Relaxed) > 0;

        // --- Idle --------------------------------------------------------
        if state == State::Idle {
            if !has_players {
                continue;
            }
            msg!("Players present — connecting to daemon");
            send_packet(&heartbeat_pkt);
            LAST_DAEMON_HEARTBEAT.store(epoch_secs(), Ordering::Relaxed);
            CONNECTED.store(true, Ordering::Relaxed);
            state = State::Connected;
            secs_since_heartbeat = 0;
            continue;
        }

        // --- Active but players left — go idle ---------------------------
        if !has_players {
            if state == State::Connected || state == State::Grace {
                send_packet(&disconnect_pkt);
            }
            CONNECTED.store(false, Ordering::Relaxed);
            LAST_DAEMON_HEARTBEAT.store(0, Ordering::Relaxed);
            msg!("No players — disconnected from daemon");
            state = State::Idle;
            continue;
        }

        // --- Active with players — heartbeat & liveness ------------------
        secs_since_heartbeat += 1;
        let interval = if state == State::Reconnecting {
            RECONNECT_INTERVAL_SECS
        } else {
            HEARTBEAT_INTERVAL_SECS
        };

        if secs_since_heartbeat >= interval {
            secs_since_heartbeat = 0;
            send_packet(&heartbeat_pkt);
        }

        state = update_liveness(state);
    }
}

// -- Helpers ----------------------------------------------------------------

fn send_packet(packet: &[u8]) {
    if let Some(ref net) = *NET.lock().unwrap() {
        if let Err(e) = net.send(packet) {
            warn!("Heartbeat: send error: {e}");
        }
    }
}

fn update_liveness(current: State) -> State {
    let last = LAST_DAEMON_HEARTBEAT.load(Ordering::Relaxed);
    let now = epoch_secs();
    let since_last = if last > 0 { now - last } else { i64::MAX };
    let alive = since_last < DAEMON_TIMEOUT_SECS;

    CONNECTED.store(alive, Ordering::Relaxed);

    let new = match (alive, since_last >= RECONNECT_GRACE_SECS) {
        (true, _) => State::Connected,
        (false, false) => State::Grace,
        (false, true) => State::Reconnecting,
    };

    if new != current {
        match new {
            State::Connected if current == State::Reconnecting => {
                warn!("Reconnected to daemon");
            }
            State::Connected => {
                msg!("Daemon heartbeat restored");
            }
            State::Grace => {
                warn!("Daemon heartbeat lost — marking as disconnected");
            }
            State::Reconnecting => {
                warn!(
                    "Disconnected for {since_last}s — reconnect mode (every {RECONNECT_INTERVAL_SECS}s)"
                );
            }
            State::Idle => unreachable!(),
        }
    }

    new
}
