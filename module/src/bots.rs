use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use gmod::lua::State as LuaState;

use crate::receiver::VoicePacket;
use crate::voice_hook;
use crate::{DETOUR, GET_CLIENT, PLAYER_COUNT, SERVER_PTR, VOICE_QUEUE};

// -- Diagnostic counters (queryable via voice_relay.GetStats()) ----------------
pub(crate) static STAT_PACKETS_RECEIVED: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_PACKETS_INJECTED: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_PACKETS_DROPPED: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_INJECT_CALLS: AtomicU64 = AtomicU64::new(0);

const MAX_VOICE_BOTS: usize = 30;
const BOT_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const BOT_CLEANUP_INTERVAL: Duration = Duration::from_secs(30);
const BOT_PENDING_TIMEOUT: Duration = Duration::from_secs(5);
const BOT_PENDING_MAX_RETRIES: u32 = 3;

#[derive(Clone)]
enum BotState {
    Pending { since: Instant, retries: u32 },
    Active { original_steamid: u64 },
}

struct VoiceBot {
    remote_steamid: u64,
    channel: u16,
    slot: i32,
    state: BotState,
    last_voice: Instant,
}

static VOICE_BOTS: LazyLock<Mutex<HashMap<u64, VoiceBot>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static LAST_BOT_CLEANUP: LazyLock<Mutex<Instant>> = LazyLock::new(|| Mutex::new(Instant::now()));

// -- Bot lifecycle ----------------------------------------------------------

unsafe fn get_human_count(lua: LuaState) -> i32 {
    lua.get_global(lua_string!("player"));
    lua.get_field(-1, lua_string!("GetHumans"));
    if !lua.pcall_ignore(0, 1) {
        lua.pop();
        return 0;
    }
    let count = lua.len(-1);
    lua.pop_n(2);
    count
}

unsafe fn has_real_players(lua: LuaState) -> bool {
    get_human_count(lua) > 0
}

pub(crate) unsafe fn spawn_voice_bot(lua: LuaState, remote_steamid: u64, channel: u16, retries: u32) {
    {
        let bots = VOICE_BOTS.lock().unwrap();
        if bots.len() >= MAX_VOICE_BOTS {
            warn!("Cannot spawn bot for {remote_steamid}: limit of {MAX_VOICE_BOTS} reached");
            return;
        }
        if bots.contains_key(&remote_steamid) {
            return;
        }
    }

    let bot_name = format!("Voice_{remote_steamid}");

    lua.get_global(lua_string!("player"));
    lua.get_field(-1, lua_string!("CreateNextBot"));
    lua.push_string(&bot_name);
    if !lua.pcall_ignore(1, 1) {
        lua.pop();
        warn!("Failed to create voice bot for {remote_steamid}");
        return;
    }
    lua.remove(-2);

    lua.get_global(lua_string!("IsValid"));
    lua.push_value(-2);
    if !lua.pcall_ignore(1, 1) {
        lua.pop();
        warn!("Failed to validate voice bot for {remote_steamid}");
        return;
    }
    if !lua.get_boolean(-1) {
        lua.pop_n(2);
        warn!("Failed to create voice bot for {remote_steamid}");
        return;
    }
    lua.pop();

    lua.get_field(-1, lua_string!("EntIndex"));
    lua.push_value(-2);
    if !lua.pcall_ignore(1, 1) {
        lua.pop();
        warn!("Failed to get bot EntIndex for {remote_steamid}");
        return;
    }
    let ent_index = lua.to_number(-1) as i32;
    lua.pop();

    lua.get_field(-1, lua_string!("SetNoDraw"));
    lua.push_value(-2);
    lua.push_boolean(true);
    lua.pcall_ignore(2, 0);

    lua.get_field(-1, lua_string!("SetNotSolid"));
    lua.push_value(-2);
    lua.push_boolean(true);
    lua.pcall_ignore(2, 0);

    lua.get_field(-1, lua_string!("StripWeapons"));
    lua.push_value(-2);
    lua.pcall_ignore(1, 0);

    // Do NOT put the bot in spectator mode (Spectate) — Source engine may
    // apply spectator-specific voice routing rules that interfere with
    // SV_BroadcastVoiceData when real players are also talking.  Instead
    // we freeze the bot in place far below the map so it cannot interact
    // with anything while still counting as a normal alive player for
    // voice routing purposes.
    lua.get_field(-1, lua_string!("SetMoveType"));
    lua.push_value(-2);
    lua.push_number(0.0); // MOVETYPE_NONE
    lua.pcall_ignore(2, 0);

    // Position the bot far below the map
    lua.get_global(lua_string!("Vector"));
    lua.push_number(0.0);
    lua.push_number(0.0);
    lua.push_number(-16384.0);
    if lua.pcall_ignore(3, 1) {
        // Stack: [bot_entity, vector]
        lua.get_field(-2, lua_string!("SetPos"));
        // Stack: [bot_entity, vector, SetPos_fn]
        lua.push_value(-3); // self (bot entity)
        // Stack: [bot_entity, vector, SetPos_fn, bot_entity_copy]
        lua.push_value(-3); // vector (shifted by prior push)
        // Stack: [bot_entity, vector, SetPos_fn, bot_entity_copy, vector_copy]
        lua.pcall_ignore(2, 0);
        // Stack: [bot_entity, vector]
        lua.pop(); // pop vector
        // Stack: [bot_entity]
    }

    lua.push_string(&remote_steamid.to_string());
    lua.set_field(-2, lua_string!("cross_server_speaker"));

    lua.push_number(channel as f64);
    lua.set_field(-2, lua_string!("cross_server_channel"));

    lua.pop();

    let slot = ent_index - 1;
    let now = Instant::now();
    let mut bots = VOICE_BOTS.lock().unwrap();
    bots.insert(remote_steamid, VoiceBot {
        remote_steamid,
        channel,
        slot,
        state: BotState::Pending { since: now, retries },
        last_voice: now,
    });

    if retries > 0 {
        msg!("Voice bot respawned for {remote_steamid} (entity {ent_index}, attempt {}), validating...", retries + 1);
    } else {
        msg!("Voice bot spawned for {remote_steamid} (entity {ent_index}), validating...");
    }
}

unsafe fn remove_voice_bot(lua: LuaState, slot: i32, remote_steamid: u64) {
    let ent_index = slot + 1;
    lua.get_global(lua_string!("Entity"));
    lua.push_number(ent_index as f64);
    if !lua.pcall_ignore(1, 1) {
        return;
    }

    lua.get_global(lua_string!("IsValid"));
    lua.push_value(-2);
    if !lua.pcall_ignore(1, 1) {
        lua.pop();
        return;
    }
    if lua.get_boolean(-1) {
        lua.pop();
        lua.get_field(-1, lua_string!("Kick"));
        lua.push_value(-2);
        lua.push_string("Voice relay ended");
        lua.pcall_ignore(2, 0);
        msg!("Voice bot removed for {remote_steamid} (entity {ent_index})");
    } else {
        lua.pop();
    }

    lua.pop();
}

pub(crate) unsafe fn remove_all_voice_bots(lua: LuaState) {
    let bots: Vec<(u64, i32)> = {
        let mut guard = VOICE_BOTS.lock().unwrap();
        let entries: Vec<(u64, i32)> = guard.values().map(|b| (b.remote_steamid, b.slot)).collect();
        guard.clear();
        entries
    };

    for (steamid, slot) in bots {
        remove_voice_bot(lua, slot, steamid);
    }
}

// -- Pending bot validation -------------------------------------------------

unsafe fn validate_pending_bots(bots: &mut HashMap<u64, VoiceBot>) {
    let sv = SERVER_PTR.load(Ordering::Relaxed);
    let get_client = match *GET_CLIENT.lock().unwrap() {
        Some(f) if !sv.is_null() => f,
        _ => return,
    };

    for bot in bots.values_mut() {
        if let BotState::Pending { since, .. } = &bot.state {
            let elapsed = Instant::now().duration_since(*since);

            let iclient = get_client(sv, bot.slot);
            if iclient.is_null() {
                if elapsed >= BOT_PENDING_TIMEOUT {
                    warn!("GetClient({}) still null for bot {} after {:.1}s", bot.slot, bot.remote_steamid, elapsed.as_secs_f32());
                }
                continue;
            }

            let sid: u64 = std::ptr::read_unaligned(
                (iclient as *const u8).add(voice_hook::ICLIENT_STEAMID_OFFSET) as *const u64,
            );

            if sid != 0 {
                msg!("Voice bot ready for {}: slot {}, engine SteamID {}", bot.remote_steamid, bot.slot, sid);
                bot.state = BotState::Active { original_steamid: sid };
            } else if elapsed >= BOT_PENDING_TIMEOUT {
                warn!("Voice bot for {} still pending after {:.1}s (SteamID still 0)", bot.remote_steamid, elapsed.as_secs_f32());
            }
        }
    }
}

// -- Hooks ------------------------------------------------------------------

/// Hook: PlayerDisconnected — remove all voice bots when server empties.
#[lua_function]
unsafe fn hook_player_disconnect(lua: LuaState) -> i32 {
    lua.get_field(1, lua_string!("IsBot"));
    lua.push_value(1);
    if !lua.pcall_ignore(1, 1) {
        return 0;
    }
    if lua.get_boolean(-1) {
        lua.pop();
        return 0;
    }
    lua.pop();

    lua.get_global(lua_string!("timer"));
    lua.get_field(-1, lua_string!("Simple"));
    lua.push_number(1.0);
    lua.push_function(try_remove_all_bots);
    lua.pcall_ignore(2, 0);
    lua.pop();
    0
}

#[lua_function]
unsafe fn try_remove_all_bots(lua: LuaState) -> i32 {
    if !has_real_players(lua) {
        remove_all_voice_bots(lua);
    }
    0
}

pub(crate) unsafe fn install_bot_hooks(lua: LuaState) {
    lua.get_global(lua_string!("hook"));
    lua.get_field(-1, lua_string!("Add"));
    lua.push_string("PlayerDisconnected");
    lua.push_string("__voice-relay_bot_cleanup");
    lua.push_function(hook_player_disconnect);
    lua.pcall_ignore(3, 0);
    lua.pop();
}

pub(crate) unsafe fn remove_bot_hooks(lua: LuaState) {
    lua.get_global(lua_string!("hook"));
    lua.get_field(-1, lua_string!("Remove"));
    lua.push_string("PlayerDisconnected");
    lua.push_string("__voice-relay_bot_cleanup");
    lua.pcall_ignore(2, 0);
    lua.pop();
}

// -- Think hook -------------------------------------------------------------

#[lua_function]
pub(crate) unsafe fn think_hook(lua: LuaState) -> i32 {
    // Update player count for heartbeat suppression (read by heartbeat thread)
    PLAYER_COUNT.store(get_human_count(lua) as u32, Ordering::Relaxed);

    let packets: Vec<VoicePacket> = {
        match VOICE_QUEUE.lock() {
            Ok(mut q) => q.drain(..).collect(),
            Err(_) => return 0,
        }
    };

    let now = Instant::now();

    // Group packets by speaker
    let mut by_speaker: HashMap<u64, Vec<VoicePacket>> = HashMap::new();
    for pkt in packets {
        by_speaker.entry(pkt.speaker_steamid).or_default().push(pkt);
    }

    struct InjectionWork {
        slot: i32,
        original_steamid: u64,
        speaker_steamid: u64,
        packets: Vec<VoicePacket>,
    }

    let mut injections: Vec<InjectionWork> = Vec::new();
    let mut to_spawn: Vec<(u64, u16)> = Vec::new();
    let mut to_remove: Vec<(u64, i32)> = Vec::new();
    let mut to_respawn: Vec<(u64, u16, u32)> = Vec::new();

    {
        let mut bots = VOICE_BOTS.lock().unwrap();

        validate_pending_bots(&mut bots);

        // Periodic stale bot cleanup (also removes stuck pending bots)
        let should_cleanup = {
            let mut last = LAST_BOT_CLEANUP.lock().unwrap();
            if now.duration_since(*last) >= BOT_CLEANUP_INTERVAL {
                *last = now;
                true
            } else {
                false
            }
        };

        if should_cleanup {
            let stale_active: Vec<u64> = bots
                .iter()
                .filter(|(_, b)| matches!(&b.state, BotState::Active { .. }) && now.duration_since(b.last_voice) >= BOT_IDLE_TIMEOUT)
                .map(|(&sid, _)| sid)
                .collect();

            for sid in stale_active {
                if let Some(bot) = bots.remove(&sid) {
                    to_remove.push((sid, bot.slot));
                }
            }

            // Retry stuck pending bots
            let stuck_pending: Vec<(u64, u16, i32, u32)> = bots
                .iter()
                .filter_map(|(&sid, b)| match &b.state {
                    BotState::Pending { since, retries } if now.duration_since(*since) >= BOT_PENDING_TIMEOUT => {
                        Some((sid, b.channel, b.slot, *retries))
                    }
                    _ => None,
                })
                .collect();

            for (sid, channel, slot, retries) in stuck_pending {
                bots.remove(&sid);
                to_remove.push((sid, slot));
                if retries < BOT_PENDING_MAX_RETRIES {
                    warn!(
                        "Voice bot for {sid} stuck in pending (attempt {}/{}), respawning...",
                        retries + 1,
                        BOT_PENDING_MAX_RETRIES,
                    );
                    to_respawn.push((sid, channel, retries + 1));
                } else {
                    warn!(
                        "Voice bot for {sid} failed to become active after {} attempts, giving up",
                        BOT_PENDING_MAX_RETRIES,
                    );
                }
            }
        }

        // Process incoming voice packets
        let mut available_slots = MAX_VOICE_BOTS.saturating_sub(bots.len());

        for (steamid, pkts) in by_speaker {
            if let Some(bot) = bots.get_mut(&steamid) {
                bot.last_voice = now;
                if let BotState::Active { original_steamid } = bot.state {
                    injections.push(InjectionWork {
                        slot: bot.slot,
                        original_steamid,
                        speaker_steamid: steamid,
                        packets: pkts,
                    });
                } else {
                    let pkt_count = pkts.len();
                    msg!("Bot for {steamid} not yet active (pending), buffered {pkt_count} packet(s) will be dropped");
                    STAT_PACKETS_DROPPED.fetch_add(pkt_count as u64, Ordering::Relaxed);
                }
            } else if available_slots > 0 {
                let channel = pkts.first().map(|p| p.channel).unwrap_or(0);
                to_spawn.push((steamid, channel));
                available_slots -= 1;
            } else {
                let pkt_count = pkts.len();
                STAT_PACKETS_DROPPED.fetch_add(pkt_count as u64, Ordering::Relaxed);
                warn!("Max voice bots ({MAX_VOICE_BOTS}) reached, dropping {pkt_count} packet(s) from {steamid}");
            }
        }
    }

    // Remove stale/stuck bots (Lua calls, outside VOICE_BOTS lock)
    for (steamid, slot) in &to_remove {
        remove_voice_bot(lua, *slot, *steamid);
    }

    // Respawn stuck pending bots with incremented retry count
    for (steamid, channel, retries) in to_respawn {
        spawn_voice_bot(lua, steamid, channel, retries);
    }

    // Spawn new bots (re-locks VOICE_BOTS internally)
    for (steamid, channel) in to_spawn {
        spawn_voice_bot(lua, steamid, channel, 0);
    }

    // Inject voice through active bots
    let mut stolen_slots: Vec<u64> = Vec::new();
    for work in &injections {
        if !inject_voice_packets(
            work.slot,
            work.original_steamid,
            work.speaker_steamid,
            &work.packets,
        ) {
            stolen_slots.push(work.speaker_steamid);
        }
    }

    // Handle bots whose slots were stolen — remove and respawn
    if !stolen_slots.is_empty() {
        let mut bots = VOICE_BOTS.lock().unwrap();
        let stolen_with_channel: Vec<(u64, u16)> = stolen_slots
            .iter()
            .map(|sid| {
                let channel = bots.get(sid).map(|b| b.channel).unwrap_or(0);
                (*sid, channel)
            })
            .collect();
        for steamid in &stolen_slots {
            bots.remove(steamid);
        }
        drop(bots);
        for (steamid, channel) in stolen_with_channel {
            msg!("Respawning voice bot for {steamid} (slot was reused)");
            spawn_voice_bot(lua, steamid, channel, 0);
        }
    }

    0
}

// -- Voice injection --------------------------------------------------------

/// Returns `true` on success, `false` if the bot slot was stolen.
unsafe fn inject_voice_packets(
    slot: i32,
    original_steamid: u64,
    speaker_steamid: u64,
    packets: &[VoicePacket],
) -> bool {
    let sv = SERVER_PTR.load(Ordering::Relaxed);
    let get_client = match *GET_CLIENT.lock().unwrap() {
        Some(f) if !sv.is_null() => f,
        _ => return true,
    };

    let bot_iclient = get_client(sv, slot);
    if bot_iclient.is_null() {
        return false;
    }

    let current_sid: u64 = std::ptr::read_unaligned(
        (bot_iclient as *const u8).add(voice_hook::ICLIENT_STEAMID_OFFSET) as *const u64,
    );
    if current_sid != original_steamid {
        warn!("Bot slot {slot} SteamID changed ({original_steamid} → {current_sid}), slot was stolen");
        return false;
    }

    let detour_guard = DETOUR.lock().unwrap();
    let detour = match detour_guard.as_ref() {
        Some(d) => d,
        None => return true,
    };

    STAT_INJECT_CALLS.fetch_add(1, Ordering::Relaxed);

    // Source engine client-side voice has built-in jitter buffering, so injecting
    // multiple packets in a single tick is safe — the client decoder processes
    // frames sequentially at codec rate regardless of server-side batching.
    for packet in packets {
        msg!("Injecting voice from {} via bot slot {} ({} bytes)", speaker_steamid, slot, packet.voice_data.len());

        let total_len = protocol::STEAMID_SIZE + packet.voice_data.len();
        let mut data_buf = vec![0u8; total_len];
        data_buf[..protocol::STEAMID_SIZE]
            .copy_from_slice(&speaker_steamid.to_le_bytes());
        data_buf[protocol::STEAMID_SIZE..].copy_from_slice(&packet.voice_data);

        detour.call(
            bot_iclient,
            total_len as i32,
            data_buf.as_mut_ptr(),
            speaker_steamid as i64,
        );

        STAT_PACKETS_INJECTED.fetch_add(1, Ordering::Relaxed);
    }

    true
}
