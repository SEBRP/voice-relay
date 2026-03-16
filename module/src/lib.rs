#![allow(unsafe_op_in_unsafe_fn)]

#[macro_use]
extern crate gmod;

#[macro_export]
macro_rules! msg {
    ($($arg:tt)*) => {
        if $crate::DEBUG.load(::std::sync::atomic::Ordering::Relaxed) {
            println!("[voice-relay] {}", format_args!($($arg)*));
        }
    };
}

#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => { println!("[voice-relay] Warning: {}", format_args!($($arg)*)) };
}

mod net;
mod receiver;
mod voice_hook;
mod bots;

#[cfg(target_os = "linux")]
mod elf_util;

use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use gmod::lua::State as LuaState;
use net::Net;
use receiver::{Receiver, VoicePacket};
use voice_hook::SvBroadcastVoiceDataFn;

pub(crate) static NET: LazyLock<Mutex<Option<Net>>> = LazyLock::new(|| Mutex::new(None));
pub(crate) static DETOUR: LazyLock<Mutex<Option<gmod::detour::GenericDetour<SvBroadcastVoiceDataFn>>>> =
    LazyLock::new(|| Mutex::new(None));
pub(crate) static VOICE_QUEUE: LazyLock<Arc<Mutex<VecDeque<VoicePacket>>>> =
    LazyLock::new(|| Arc::new(Mutex::new(VecDeque::new())));
static RECEIVER: LazyLock<Mutex<Option<Receiver>>> = LazyLock::new(|| Mutex::new(None));
pub(crate) static GET_CLIENT: LazyLock<Mutex<Option<voice_hook::GetClientFn>>> = LazyLock::new(|| Mutex::new(None));
pub(crate) static CROSS_SERVER_SPEAKERS: LazyLock<Mutex<HashMap<u64, u16>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static HEARTBEAT_HANDLE: LazyLock<Mutex<Option<HeartbeatHandle>>> = LazyLock::new(|| Mutex::new(None));

pub(crate) static SERVER_PTR: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
#[cfg(not(target_os = "windows"))]
pub static DEBUG: AtomicBool = AtomicBool::new(false);

// Default to enabled on Windows for easier first-time diagnostics.
#[cfg(target_os = "windows")]
pub static DEBUG: AtomicBool = AtomicBool::new(true);
static CONNECTED: AtomicBool = AtomicBool::new(false);

/// Tracks whether Connect() has been called and resources are allocated.
/// Separate from CONNECTED which tracks daemon liveness.
static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// Epoch seconds of the last DaemonHeartbeat we received (0 = never).
pub(crate) static LAST_DAEMON_HEARTBEAT: AtomicI64 = AtomicI64::new(0);

/// Current human player count — updated from the Think hook, read by the
/// heartbeat thread.  When zero the module suppresses outgoing heartbeats
/// so the daemon doesn't waste traffic relaying to an empty server.
pub(crate) static PLAYER_COUNT: AtomicU32 = AtomicU32::new(0);

/// If no daemon heartbeat arrives within this window we consider it offline.
const DAEMON_HEARTBEAT_TIMEOUT_SECS: i64 = 90;

/// After being disconnected this long, switch to aggressive reconnect cadence.
const RECONNECT_GRACE_SECS: i64 = 120;

/// Heartbeat send interval during normal operation (seconds).
const HEARTBEAT_INTERVAL_SECS: u64 = 60;

/// Heartbeat send interval during reconnect mode (seconds).
const RECONNECT_INTERVAL_SECS: u64 = 30;

// -- Lua API ----------------------------------------------------------------

/// voice_relay.Connect(daemon_ip, daemon_port)
#[lua_function]
unsafe fn connect(lua: LuaState) -> i32 {
    let daemon_ip = lua.check_string(1).to_string();
    let daemon_port = lua.check_number(2) as u16;

    let daemon_addr: SocketAddr = match format!("{daemon_ip}:{daemon_port}").parse() {
        Ok(a) => a,
        Err(e) => {
            warn!("Invalid daemon address {daemon_ip}:{daemon_port}: {e}");
            return 0;
        }
    };

    // If already initialized (e.g. map change re-running autorun), just
    // re-install Lua hooks that were cleared by the map change.
    if INITIALIZED.load(Ordering::Relaxed) {
        msg!("Already initialized — re-installing Lua hooks (map change?)");
        install_think_hook(lua);
        bots::install_bot_hooks(lua);
        return 0;
    }
    INITIALIZED.store(true, Ordering::Relaxed);
    CONNECTED.store(true, Ordering::Relaxed);

    let socket = match UdpSocket::bind("0.0.0.0:0") {
        Ok(s) => s,
        Err(e) => {
            warn!("Failed to bind UDP socket: {e}");
            CONNECTED.store(false, Ordering::Relaxed);
            INITIALIZED.store(false, Ordering::Relaxed);
            return 0;
        }
    };

    if let Err(e) = socket.set_read_timeout(Some(Duration::from_millis(100))) {
        warn!("Failed to set socket read timeout: {e}");
        CONNECTED.store(false, Ordering::Relaxed);
        INITIALIZED.store(false, Ordering::Relaxed);
        return 0;
    }

    let local_addr = socket.local_addr().ok();
    msg!("UDP socket bound to {:?}", local_addr);

    let socket = Arc::new(socket);

    {
        let mut net_guard = NET.lock().unwrap();
        *net_guard = Some(Net::new(socket.clone(), daemon_addr));
    }

    {
        let mut recv_guard = RECEIVER.lock().unwrap();
        *recv_guard = Some(Receiver::start(socket, VOICE_QUEUE.clone()));
        msg!("Receiver started");
    }

    start_heartbeat();
    bots::install_bot_hooks(lua);

    // Optimistic: set the daemon heartbeat timestamp to now so the first
    // 90 s window doesn't immediately mark us as disconnected.
    LAST_DAEMON_HEARTBEAT.store(epoch_secs(), Ordering::Relaxed);

    msg!("Connected to daemon {daemon_addr}");
    0
}

/// voice_relay.IsConnected() -> bool
#[lua_function]
unsafe fn is_connected(lua: LuaState) -> i32 {
    lua.push_boolean(CONNECTED.load(Ordering::Relaxed));
    1
}

/// voice_relay.CrossServerVoice(steamid64_string, enabled, channel)
/// channel is an optional 2-byte routing number (0 if omitted)
#[lua_function]
unsafe fn cross_server_voice(lua: LuaState) -> i32 {
    let sid_str = lua.check_string(1).to_string();
    let enabled = lua.get_boolean(2);
    let channel = lua.to_number(3) as u16; // returns 0.0 if arg is nil/absent
    if let Ok(steamid) = sid_str.parse::<u64>() {
        let mut speakers = CROSS_SERVER_SPEAKERS.lock().unwrap();
        if enabled {
            speakers.insert(steamid, channel);
        } else {
            speakers.remove(&steamid);
        }
    }
    0
}

/// voice_relay.SetDebug(enabled)
#[lua_function]
unsafe fn set_debug(lua: LuaState) -> i32 {
    let enabled = lua.get_boolean(1);
    DEBUG.store(enabled, Ordering::Relaxed);
    if enabled {
        println!("[voice-relay] Debug logging enabled");
    } else {
        println!("[voice-relay] Debug logging disabled");
    }
    0
}

/// voice_relay.GetDebug() -> bool
#[lua_function]
unsafe fn get_debug(lua: LuaState) -> i32 {
    lua.push_boolean(DEBUG.load(Ordering::Relaxed));
    1
}

/// voice_relay.GetStats() -> table { received, injected, dropped, inject_calls }
/// Diagnostic counters for monitoring voice relay health at runtime.
#[lua_function]
unsafe fn get_stats(lua: LuaState) -> i32 {
    use bots::{STAT_PACKETS_RECEIVED, STAT_PACKETS_INJECTED, STAT_PACKETS_DROPPED, STAT_INJECT_CALLS};
    lua.new_table();

    lua.push_number(STAT_PACKETS_RECEIVED.load(Ordering::Relaxed) as f64);
    lua.set_field(-2, lua_string!("received"));

    lua.push_number(STAT_PACKETS_INJECTED.load(Ordering::Relaxed) as f64);
    lua.set_field(-2, lua_string!("injected"));

    lua.push_number(STAT_PACKETS_DROPPED.load(Ordering::Relaxed) as f64);
    lua.set_field(-2, lua_string!("dropped"));

    lua.push_number(STAT_INJECT_CALLS.load(Ordering::Relaxed) as f64);
    lua.set_field(-2, lua_string!("inject_calls"));

    lua.push_boolean(CONNECTED.load(Ordering::Relaxed));
    lua.set_field(-2, lua_string!("connected"));

    let queue_len = match VOICE_QUEUE.lock() {
        Ok(q) => q.len(),
        Err(_) => 0,
    };
    lua.push_number(queue_len as f64);
    lua.set_field(-2, lua_string!("queue_len"));

    1
}

/// voice_relay.DumpIClient(player_slot)
/// Diagnostic: scan a player's IClient memory for SteamID-like values.
/// Helps find the correct ICLIENT_STEAMID_OFFSET after engine updates.
/// Usage: `lua_run voice_relay.DumpIClient(0)` (slot 0 = first player)
#[lua_function]
unsafe fn dump_iclient(lua: LuaState) -> i32 {
    let slot = lua.check_number(1) as i32;

    let sv = SERVER_PTR.load(Ordering::Relaxed);
    let get_client = match *GET_CLIENT.lock().unwrap() {
        Some(f) if !sv.is_null() => f,
        _ => {
            warn!("DumpIClient: sv or GetClient not available");
            return 0;
        }
    };

    let iclient = get_client(sv, slot);
    if iclient.is_null() {
        warn!("DumpIClient: GetClient({slot}) returned null");
        return 0;
    }

    // SteamID64 for a real player starts with 7656119xxxxxxxxxx
    // That's 0x0110000100000000 + account_id range
    const STEAM_BASE: u64 = 76561197960265728; // 0x0110000100000001
    const STEAM_MAX: u64 = 76561202255233023;  // generous upper bound

    println!("[voice-relay] DumpIClient: slot={slot}, IClient={iclient:?}");
    println!("[voice-relay] Current ICLIENT_STEAMID_OFFSET = {}", voice_hook::ICLIENT_STEAMID_OFFSET);

    // Scan bytes 0..512 for anything that looks like a SteamID64
    let base = iclient as *const u8;
    for offset in 0..504_usize {
        let val: u64 = std::ptr::read_unaligned(base.add(offset) as *const u64);
        if val >= STEAM_BASE && val <= STEAM_MAX {
            let marker = if offset == voice_hook::ICLIENT_STEAMID_OFFSET {
                " ← CURRENT OFFSET"
            } else {
                ""
            };
            println!("[voice-relay]   offset {offset}: SteamID64 = {val}{marker}");
        }
    }

    // Also show what the current offset actually reads
    let current_val: u64 = std::ptr::read_unaligned(
        base.add(voice_hook::ICLIENT_STEAMID_OFFSET) as *const u64,
    );
    println!(
        "[voice-relay] Value at current offset {}: {current_val} (hex: {current_val:#018x})",
        voice_hook::ICLIENT_STEAMID_OFFSET,
    );

    0
}

// -- Heartbeat --------------------------------------------------------------

use protocol::epoch_secs;

#[derive(Clone, Copy, PartialEq)]
enum DaemonState {
    Connected,
    /// Lost heartbeat, still within grace period before aggressive reconnect.
    Grace,
    /// Disconnected longer than RECONNECT_GRACE_SECS — aggressive cadence.
    Reconnecting,
}

struct HeartbeatHandle {
    running: Arc<std::sync::atomic::AtomicBool>,
    thread: thread::JoinHandle<()>,
}

fn start_heartbeat() {
    stop_heartbeat();

    let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let running_clone = running.clone();

    let thread = thread::spawn(move || {
        let header = protocol::build_header(protocol::PacketType::Heartbeat);
        let mut state = DaemonState::Connected;

        while running_clone.load(Ordering::Relaxed) {
            // Suppress heartbeat when no human players are connected —
            // the daemon will time us out and stop relaying voice to us.
            let has_players = PLAYER_COUNT.load(Ordering::Relaxed) > 0;
            if has_players {
                if let Some(ref net) = *NET.lock().unwrap() {
                    if let Err(e) = net.send(&header) {
                        warn!("Heartbeat: send error: {e}");
                    }
                }
            }

            // Determine current liveness
            let last = LAST_DAEMON_HEARTBEAT.load(Ordering::Relaxed);
            let now = epoch_secs();
            let since_last = if last > 0 { now - last } else { i64::MAX };
            let alive = since_last < DAEMON_HEARTBEAT_TIMEOUT_SECS;
            CONNECTED.store(alive, Ordering::Relaxed);

            // Derive the new state and log transitions
            let new_state = match (alive, since_last >= RECONNECT_GRACE_SECS) {
                (true, _) => DaemonState::Connected,
                (false, false) => DaemonState::Grace,
                (false, true) => DaemonState::Reconnecting,
            };

            if new_state != state {
                match new_state {
                    DaemonState::Connected if state == DaemonState::Reconnecting => {
                        warn!("Reconnected to daemon");
                    }
                    DaemonState::Connected => {
                        msg!("Daemon heartbeat restored");
                    }
                    DaemonState::Grace => {
                        warn!("Daemon heartbeat lost — marking as disconnected");
                    }
                    DaemonState::Reconnecting => {
                        warn!("Disconnected for {since_last}s — reconnect mode (every {RECONNECT_INTERVAL_SECS}s)");
                    }
                }
                state = new_state;
            }

            let sleep_secs = match state {
                DaemonState::Reconnecting => RECONNECT_INTERVAL_SECS,
                _ => HEARTBEAT_INTERVAL_SECS,
            };

            // Sleep in 1s increments so the thread exits promptly on shutdown
            for _ in 0..sleep_secs {
                if !running_clone.load(Ordering::Relaxed) {
                    return;
                }
                thread::sleep(Duration::from_secs(1));
            }
        }
    });

    *HEARTBEAT_HANDLE.lock().unwrap() = Some(HeartbeatHandle { running, thread });
}

fn stop_heartbeat() {
    if let Some(handle) = HEARTBEAT_HANDLE.lock().unwrap().take() {
        handle.running.store(false, Ordering::Relaxed);
        let _ = handle.thread.join();
    }
}

// -- Engine internals -------------------------------------------------------

unsafe fn install_voice_hook(lua: LuaState) {
    let (engine, engine_path) = match open_library_srv!("engine") {
        Ok(lib) => lib,
        Err(e) => lua.error(format!("Failed to open engine library: {e}")),
    };
    msg!("Opened engine from: {engine_path}");

    let target_fn = match find_broadcast_voice(&engine) {
        Some(f) => f,
        None => lua.error("Could not locate SV_BroadcastVoiceData"),
    };

    // On Windows, extract sv from the function *before* the detour overwrites
    // the first bytes with a JMP.
    #[cfg(target_os = "windows")]
    {
        extract_sv_from_fn(target_fn as *const u8);
    }

    match gmod::detour::GenericDetour::new(
        target_fn,
        voice_hook::hooked_broadcast_voice_data as SvBroadcastVoiceDataFn,
    ) {
        Ok(detour) => {
            if let Err(e) = detour.enable() {
                lua.error(format!("Failed to enable detour: {e:?}"));
            }
            *DETOUR.lock().unwrap() = Some(detour);
            msg!("Hooked SV_BroadcastVoiceData");
        }
        Err(e) => lua.error(format!("Failed to create detour: {e:?}")),
    }

    find_server_internals(&engine);

    // Engine is already loaded by the process; don't let libloading unmap it.
    std::mem::forget(engine);
}

unsafe fn find_server_internals(engine: &gmod::libloading::Library) {
    #[cfg(target_os = "linux")]
    {
        match engine.get::<u8>(b"sv\0") {
            Ok(sym) => {
                SERVER_PTR.store(
                    &*sym as *const u8 as *mut std::ffi::c_void,
                    Ordering::Relaxed,
                );
                msg!("Found server object (sv)");
            }
            Err(e) => {
                warn!("sv dlsym lookup failed: {e}, trying ELF fallback...");
                if let Some(addr) = elf_util::resolve_engine_symbol(b"sv\0") {
                    SERVER_PTR.store(addr as *mut std::ffi::c_void, Ordering::Relaxed);
                    warn!("Found server object (sv) via ELF fallback at {addr:#x}");
                } else {
                    warn!("Could not find sv global by any method");
                }
            }
        }

        match engine.get::<voice_hook::GetClientFn>(voice_hook::GET_CLIENT_SYMBOL) {
            Ok(sym) => {
                *GET_CLIENT.lock().unwrap() = Some(*sym);
                msg!("Found CBaseServer::GetClient");
            }
            Err(e) => {
                warn!("GetClient dlsym lookup failed: {e}, trying ELF fallback...");
                if let Some(addr) = elf_util::resolve_engine_symbol(voice_hook::GET_CLIENT_SYMBOL) {
                    *GET_CLIENT.lock().unwrap() =
                        Some(std::mem::transmute::<usize, voice_hook::GetClientFn>(addr));
                    warn!("Found CBaseServer::GetClient via ELF fallback at {addr:#x}");
                } else {
                    warn!("Could not find GetClient by any method");
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        // sv was already extracted in install_voice_hook before the detour was
        // applied. Here we only need to find GetClient.
        msg!("Windows: scanning for CBaseServer::GetClient ({} signature(s))...", voice_hook::GET_CLIENT_SIGS.len());

        // Find CBaseServer::GetClient via signature scanning
        {
            use std::str::FromStr;
            let mut found = false;
            for (idx, sig_str) in voice_hook::GET_CLIENT_SIGS.iter().enumerate() {
                msg!("  Trying GetClient sig {}/{}: {}", idx + 1, voice_hook::GET_CLIENT_SIGS.len(), sig_str);
                let sig = match gmod::sigscan::Signature::from_str(sig_str) {
                    Ok(s) => s,
                    Err(e) => {
                        warn!("Bad GetClient signature '{sig_str}': {e:?}");
                        continue;
                    }
                };
                match sig.scan_module("engine") {
                    Ok(addr) => {
                        *GET_CLIENT.lock().unwrap() =
                            Some(std::mem::transmute::<*mut (), voice_hook::GetClientFn>(addr));
                        msg!("Found CBaseServer::GetClient at {:?} via sig #{}: {}", addr, idx + 1, sig_str);
                        found = true;
                        break;
                    }
                    Err(_) => {
                        msg!("  Sig #{} did not match", idx + 1);
                        continue;
                    }
                }
            }
            if !found {
                warn!("Could not find CBaseServer::GetClient via any signature — bot voice injection will not work");
            }
        }

        // Summary
        let sv = SERVER_PTR.load(Ordering::Relaxed);
        let has_get_client = GET_CLIENT.lock().unwrap().is_some();
        if !sv.is_null() && has_get_client {
            msg!("Windows engine internals: OK (sv={:?}, GetClient=found)", sv);
        } else {
            warn!(
                "Windows engine internals: INCOMPLETE (sv={}, GetClient={}) — bot injection disabled",
                if sv.is_null() { "MISSING" } else { "ok" },
                if has_get_client { "ok" } else { "MISSING" },
            );
        }
    }
}

/// On Windows, extract the `sv` global pointer from SV_BroadcastVoiceData's
/// instruction stream. The function accesses the `sv` CBaseServer global in
/// its first few instructions. Must be called *before* the detour is installed,
/// as the detour overwrites the prologue bytes.
///
/// On Windows, `sv` is a `CBaseServer*` (pointer variable) — the MOV instruction
/// loads from the address of that pointer. We need to read through it to get
/// the actual `CBaseServer*` that `GetClient` expects as `this`.
#[cfg(target_os = "windows")]
unsafe fn extract_sv_from_fn(fn_addr: *const u8) {
    msg!("Extracting sv from SV_BroadcastVoiceData at {:?}", fn_addr);
    let bytes = std::slice::from_raw_parts(fn_addr, 64);

    // Dump first 16 bytes for diagnostics
    msg!("  Prologue bytes: {:02X?}", &bytes[..16.min(bytes.len())]);

    #[cfg(target_arch = "x86")]
    {
        for i in 0..bytes.len().saturating_sub(6) {
            let ptr_to_sv: Option<*const *mut std::ffi::c_void> = match bytes[i] {
                // A1 XX XX XX XX — MOV EAX, [imm32]
                0xA1 => {
                    let addr = u32::from_le_bytes(
                        bytes[i + 1..i + 5].try_into().unwrap(),
                    );
                    msg!("Found sv pointer-variable at {addr:#010x} (MOV EAX,[imm32] at fn+{i})");
                    Some(addr as *const *mut std::ffi::c_void)
                }
                // 8B XX XX XX XX XX — MOV reg, [imm32] (ModR/M disp32)
                0x8B if i + 6 <= bytes.len()
                    && matches!(bytes[i + 1], 0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D) =>
                {
                    let addr = u32::from_le_bytes(
                        bytes[i + 2..i + 6].try_into().unwrap(),
                    );
                    msg!("Found sv pointer-variable at {addr:#010x} (MOV reg,[imm32] at fn+{i})");
                    Some(addr as *const *mut std::ffi::c_void)
                }
                _ => None,
            };

            if let Some(p) = ptr_to_sv {
                // Dereference: read the CBaseServer* stored at that address
                let sv = std::ptr::read_unaligned(p);
                if sv.is_null() {
                    warn!("sv pointer-variable found but contains null — server may not be initialized yet");
                }
                SERVER_PTR.store(sv, Ordering::Relaxed);
                msg!("Dereferenced sv -> {:?}", sv);
                return;
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    {
        for i in 0..bytes.len().saturating_sub(7) {
            // REX.W MOV reg, [RIP+disp32]:
            // 48 8B 05/0D/15/1D/25/2D/35/3D XX XX XX XX
            if bytes[i] == 0x48
                && bytes[i + 1] == 0x8B
                && matches!(bytes[i + 2], 0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D)
            {
                let disp = i32::from_le_bytes(
                    bytes[i + 3..i + 7].try_into().unwrap(),
                );
                let instruction_end = fn_addr.add(i + 7);
                let ptr_to_sv = instruction_end.offset(disp as isize) as *const *mut std::ffi::c_void;
                msg!("Found sv pointer-variable via RIP+{disp:#x} at fn+{i} -> {:?}", ptr_to_sv);

                // Dereference: read the CBaseServer* stored at that address
                let sv = std::ptr::read_unaligned(ptr_to_sv);
                if sv.is_null() {
                    warn!("sv pointer-variable found but contains null — server may not be initialized yet");
                }
                SERVER_PTR.store(sv, Ordering::Relaxed);
                msg!("Dereferenced sv -> {:?}", sv);
                return;
            }
        }
    }

    warn!("Could not extract sv global from SV_BroadcastVoiceData prologue");
}

unsafe fn find_broadcast_voice(
    engine: &gmod::libloading::Library,
) -> Option<SvBroadcastVoiceDataFn> {
    #[cfg(target_os = "linux")]
    {
        match engine.get::<SvBroadcastVoiceDataFn>(voice_hook::BROADCAST_VOICE_SYMBOL) {
            Ok(func) => {
                msg!("Found SV_BroadcastVoiceData via symbol");
                return Some(*func);
            }
            Err(e) => warn!("SV_BroadcastVoiceData dlsym lookup failed: {e}"),
        }

        if let Some(addr) = elf_util::resolve_engine_symbol(voice_hook::BROADCAST_VOICE_SYMBOL) {
            warn!("Found SV_BroadcastVoiceData via ELF fallback at {addr:#x}");
            return Some(std::mem::transmute(addr));
        }

        warn!("SV_BroadcastVoiceData not found by any method");
        None
    }

    #[cfg(target_os = "windows")]
    {
        use std::str::FromStr;
        msg!("Windows: scanning for SV_BroadcastVoiceData ({} signature(s))...", voice_hook::BROADCAST_VOICE_SIGS.len());
        for (idx, sig_str) in voice_hook::BROADCAST_VOICE_SIGS.iter().enumerate() {
            msg!("  Trying sig {}/{}: {}", idx + 1, voice_hook::BROADCAST_VOICE_SIGS.len(), sig_str);
            let sig = match gmod::sigscan::Signature::from_str(sig_str) {
                Ok(s) => s,
                Err(e) => {
                    warn!("Bad signature '{sig_str}': {e:?}");
                    continue;
                }
            };
            match sig.scan_module("engine") {
                Ok(addr) => {
                    msg!("Found SV_BroadcastVoiceData at {:?} via sig #{}: {}", addr, idx + 1, sig_str);
                    return Some(std::mem::transmute(addr));
                }
                Err(_) => {
                    msg!("  Sig #{} did not match", idx + 1);
                    continue;
                }
            }
        }
        warn!("Could not find SV_BroadcastVoiceData via any signature — voice relay will not work");
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

// -- Think hook registration ------------------------------------------------

unsafe fn install_think_hook(lua: LuaState) {
    lua.get_global(lua_string!("hook"));
    lua.get_field(-1, lua_string!("Add"));
    lua.push_string("Think");
    lua.push_string("__voice-relay_voice_recv");
    lua.push_function(bots::think_hook);
    lua.pcall_ignore(3, 0);
    lua.pop();
}

unsafe fn remove_think_hook(lua: LuaState) {
    lua.get_global(lua_string!("hook"));
    lua.get_field(-1, lua_string!("Remove"));
    lua.push_string("Think");
    lua.push_string("__voice-relay_voice_recv");
    lua.pcall_ignore(2, 0);
    lua.pop();
}

// -- Module lifecycle -------------------------------------------------------

#[gmod13_open]
unsafe fn gmod13_open(lua: LuaState) -> i32 {
    install_voice_hook(lua);
    install_think_hook(lua);
    register_lua_api(lua);

    msg!("Module loaded");
    println!("[voice-relay] Version {} loaded!", env!("CARGO_PKG_VERSION"));
    0
}

#[gmod13_close]
unsafe fn gmod13_close(lua: LuaState) -> i32 {
    bots::remove_bot_hooks(lua);
    bots::remove_all_voice_bots(lua);
    remove_think_hook(lua);
    stop_heartbeat();

    if let Some(ref net) = *NET.lock().unwrap() {
        if CONNECTED.load(Ordering::Relaxed) {
            let header = protocol::build_header(protocol::PacketType::Disconnect);
            let _ = net.send(&header);
        }
    }

    if let Some(mut r) = RECEIVER.lock().unwrap().take() {
        r.stop();
    }
    if let Some(detour) = DETOUR.lock().unwrap().take() {
        let _ = detour.disable();
    }
    *NET.lock().unwrap() = None;
    *GET_CLIENT.lock().unwrap() = None;
    CONNECTED.store(false, Ordering::Relaxed);
    INITIALIZED.store(false, Ordering::Relaxed);
    LAST_DAEMON_HEARTBEAT.store(0, Ordering::Relaxed);
    SERVER_PTR.store(std::ptr::null_mut(), Ordering::Relaxed);
    CROSS_SERVER_SPEAKERS.lock().unwrap().clear();

    msg!("Module unloaded");
    0
}

/// voice_relay.GetEnv(name) -> string|nil
/// Reads an OS environment variable.  Returns nil when unset.
/// GLua's os.getenv is removed for security — this exposes it from native code.
#[lua_function]
unsafe fn get_env(lua: LuaState) -> i32 {
    let name = lua.check_string(1).to_string();
    match std::env::var(&name) {
        Ok(val) => {
            lua.push_string(&val);
            1
        }
        Err(_) => {
            lua.push_nil();
            1
        }
    }
}

unsafe fn register_lua_api(lua: LuaState) {
    lua.push_globals();
    lua.push_string("voice_relay");
    lua.new_table();

    for (name, func) in [
        ("Connect", connect as _),
        ("IsConnected", is_connected as _),
        ("CrossServerVoice", cross_server_voice as _),
        ("SetDebug", set_debug as _),
        ("GetDebug", get_debug as _),
        ("GetStats", get_stats as _),
        ("DumpIClient", dump_iclient as _),
        ("GetEnv", get_env as _),
    ] {
        lua.push_string(name);
        lua.push_function(func);
        lua.set_table(-3);
    }

    lua.set_table(-3);
    lua.pop();
}
