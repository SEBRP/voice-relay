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
mod heartbeat;

#[cfg(target_os = "linux")]
mod elf_util;

use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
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

pub(crate) static SERVER_PTR: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
pub static DEBUG: AtomicBool = AtomicBool::new(false);
static CONNECTED: AtomicBool = AtomicBool::new(false);

/// Tracks whether Connect() has been called and resources are allocated.
/// Separate from CONNECTED which tracks daemon liveness.
static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// Epoch seconds of the last DaemonHeartbeat we received (0 = never).
pub(crate) static LAST_DAEMON_HEARTBEAT: AtomicI64 = AtomicI64::new(0);

/// Current human player count — updated from the Think hook, read by the
/// heartbeat thread.  When zero the module disconnects from the daemon
/// and stays idle until players join again.
pub(crate) static PLAYER_COUNT: AtomicU32 = AtomicU32::new(0);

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

    heartbeat::start();
    bots::install_bot_hooks(lua);

    msg!("Initialized for daemon {daemon_addr} — will connect when players join");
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
    // -- sv global --
    let sv_found = match engine.get::<u8>(b"sv\0") {
        Ok(sym) => {
            SERVER_PTR.store(
                &*sym as *const u8 as *mut std::ffi::c_void,
                Ordering::Relaxed,
            );
            println!("[voice-relay] sv: ok (dlsym)");
            true
        }
        Err(_dlsym_err) => {
            #[cfg(target_os = "linux")]
            if let Some(addr) = elf_util::resolve_engine_symbol(b"sv\0") {
                SERVER_PTR.store(addr as *mut std::ffi::c_void, Ordering::Relaxed);
                println!("[voice-relay] sv: ok (ELF fallback)");
                true
            } else {
                false
            }
            #[cfg(not(target_os = "linux"))]
            false
        }
    };
    if !sv_found {
        warn!("sv: FAILED — dlsym and all fallbacks exhausted");
    }

    // -- GetClient --
    let gc_found = match engine.get::<voice_hook::GetClientFn>(voice_hook::GET_CLIENT_SYMBOL) {
        Ok(sym) => {
            *GET_CLIENT.lock().unwrap() = Some(*sym);
            println!("[voice-relay] GetClient: ok (dlsym)");
            true
        }
        Err(_dlsym_err) => {
            #[cfg(target_os = "linux")]
            if let Some(addr) = elf_util::resolve_engine_symbol(voice_hook::GET_CLIENT_SYMBOL) {
                *GET_CLIENT.lock().unwrap() =
                    Some(std::mem::transmute::<usize, voice_hook::GetClientFn>(addr));
                println!("[voice-relay] GetClient: ok (ELF fallback)");
                true
            } else {
                false
            }
            #[cfg(not(target_os = "linux"))]
            false
        }
    };
    if !gc_found {
        warn!("GetClient: FAILED — dlsym and all fallbacks exhausted");
    }
}

unsafe fn find_broadcast_voice(
    engine: &gmod::libloading::Library,
) -> Option<SvBroadcastVoiceDataFn> {
    if let Ok(func) = engine.get::<SvBroadcastVoiceDataFn>(voice_hook::BROADCAST_VOICE_SYMBOL) {
        println!("[voice-relay] BroadcastVoiceData: ok (dlsym)");
        return Some(*func);
    }

    #[cfg(target_os = "linux")]
    if let Some(addr) = elf_util::resolve_engine_symbol(voice_hook::BROADCAST_VOICE_SYMBOL) {
        println!("[voice-relay] BroadcastVoiceData: ok (ELF fallback)");
        return Some(std::mem::transmute(addr));
    }

    warn!("BroadcastVoiceData: FAILED — dlsym and all fallbacks exhausted");
    None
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
    heartbeat::stop();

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
