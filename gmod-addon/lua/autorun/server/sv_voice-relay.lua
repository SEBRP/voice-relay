--[[
    voice-relay — Cross-server voice relay addon
    Drop into garrysmod/lua/autorun/server/ alongside the voice-relay binary module.
    Configure daemon address via VOICE_RELAY_ADDR / VOICE_RELAY_PORT env vars.
]]

AddCSLuaFile("autorun/client/cl_voice-relay.lua")

-- Guard against double-execution (GMod can re-run autorun files at startup)
if voice_relay and voice_relay._addon_loaded then return end

local ok, err = pcall(require, "voice-relay")
if not ok then
    ErrorNoHalt("[voice-relay] Failed to load binary module: " .. tostring(err) .. "\n")
    return
end

if not voice_relay then
    ErrorNoHalt("[voice-relay] Binary module loaded but 'voice_relay' table not found\n")
    return
end

voice_relay._addon_loaded = true

-- ── Configuration ──────────────────────────────────────────────────────────

local DAEMON_IP   = voice_relay.GetEnv("VOICE_RELAY_ADDR") or "127.0.0.1"
local DAEMON_PORT = tonumber(voice_relay.GetEnv("VOICE_RELAY_PORT")) or 4000

-- ── Channel system ─────────────────────────────────────────────────────────
-- Channels are radio frequencies players can tune into.
-- Active: transmit + receive (max 1). Passive: receive only (max 5).
-- cross_server = true → voice relayed to other servers via daemon
-- cross_server = false → local only (engine voice handles it, no daemon relay)

-- { [channel_id] = { name = string, cross_server = bool } }
local channels = {}
local next_channel_id = 1

-- { [Player] = { active = channel_id|nil, passive = { [channel_id] = true } } }
local player_channels = {}

local MAX_PASSIVE_CHANNELS = 5

local function get_player_state(ply)
    if not player_channels[ply] then
        player_channels[ply] = { active = nil, passive = {} }
    end
    return player_channels[ply]
end

local function count_passive(state)
    local n = 0
    for _ in pairs(state.passive) do n = n + 1 end
    return n
end

local function is_subscribed(state, ch_id)
    return state.active == ch_id or state.passive[ch_id] == true
end

-- ── Net messages ───────────────────────────────────────────────────────────

util.AddNetworkString("voice-relay_cross")
util.AddNetworkString("voice-relay_channels")
util.AddNetworkString("voice-relay_join")
util.AddNetworkString("voice-relay_leave")
util.AddNetworkString("voice-relay_sync")

-- Sync full channel list + player state to a single client
local function sync_to_player(ply)
    net.Start("voice-relay_sync")
    -- Channel list
    local count = table.Count(channels)
    net.WriteUInt(count, 8)
    for id, ch in pairs(channels) do
        net.WriteUInt(id, 16)
        net.WriteString(ch.name)
        net.WriteBool(ch.cross_server)
    end
    -- Player's own state
    local state = get_player_state(ply)
    net.WriteUInt(state.active or 0, 16) -- 0 = no active channel
    local passive_count = count_passive(state)
    net.WriteUInt(passive_count, 8)
    for ch_id in pairs(state.passive) do
        net.WriteUInt(ch_id, 16)
    end
    net.Send(ply)
end

-- Broadcast channel list update to all players
local function broadcast_channel_list()
    for _, ply in ipairs(player.GetHumans()) do
        sync_to_player(ply)
    end
end

-- ── Channel join/leave (client → server) ───────────────────────────────────

net.Receive("voice-relay_join", function(_, ply)
    if not IsValid(ply) or ply:IsBot() then return end
    local ch_id = net.ReadUInt(16)
    local as_active = net.ReadBool()

    if not channels[ch_id] then return end

    local state = get_player_state(ply)

    if as_active then
        -- Leave old active channel (if any)
        state.active = ch_id
        -- Remove from passive if it was there
        state.passive[ch_id] = nil
    else
        -- Passive join
        if state.active == ch_id then return end -- already active on this
        if state.passive[ch_id] then return end -- already passive
        if count_passive(state) >= MAX_PASSIVE_CHANNELS then
            -- At limit — don't join
            return
        end
        state.passive[ch_id] = true
    end

    sync_to_player(ply)
end)

net.Receive("voice-relay_leave", function(_, ply)
    if not IsValid(ply) or ply:IsBot() then return end
    local ch_id = net.ReadUInt(16)

    local state = get_player_state(ply)
    if state.active == ch_id then
        state.active = nil
    end
    state.passive[ch_id] = nil

    sync_to_player(ply)
end)

-- ── Cross-server voice PTT (client → server) ──────────────────────────────

net.Receive("voice-relay_cross", function(_, ply)
    if not IsValid(ply) or ply:IsBot() then return end
    local enabled = net.ReadBool()
    local sid = ply:SteamID64()
    if not sid then return end

    local state = get_player_state(ply)
    local ch_id = state.active

    if not enabled or not ch_id or not channels[ch_id] then
        voice_relay.CrossServerVoice(sid, false)
        return
    end

    -- Only relay to daemon if channel is cross-server
    if channels[ch_id].cross_server then
        voice_relay.CrossServerVoice(sid, true, ch_id)
    else
        -- Local-only channel — engine voice handles it, no daemon relay.
        -- But we still need to enable the microphone (client side handles that).
        voice_relay.CrossServerVoice(sid, false)
    end
end)

-- ── Voice routing ──────────────────────────────────────────────────────────

hook.Add("PlayerCanHearPlayersVoice", "__voice-relay_voice_routing", function(listener, talker)
    if not talker.voice_relay_speaker then return end

    -- Bot carrying cross-server voice — check channel subscription
    local ch_id = talker.voice_relay_channel
    if not ch_id or ch_id == 0 then
        -- Legacy / no channel — let everyone hear
        return true, false
    end

    local state = player_channels[listener]
    if not state then return false, false end

    if is_subscribed(state, ch_id) then
        return true, false
    end

    return false, false
end)

-- ── Player lifecycle ───────────────────────────────────────────────────────

hook.Add("PlayerInitialSpawn", "__voice-relay_player_init", function(ply)
    -- Defer sync slightly so client networking is ready
    timer.Simple(1, function()
        if IsValid(ply) then
            sync_to_player(ply)
        end
    end)
end)

hook.Add("PlayerDisconnected", "__voice-relay_cross_cleanup", function(ply)
    if not IsValid(ply) or ply:IsBot() then return end
    player_channels[ply] = nil
    local sid = ply:SteamID64()
    if sid then
        voice_relay.CrossServerVoice(sid, false)
    end
end)

-- ── Admin commands ─────────────────────────────────────────────────────────
-- Usage from server console or RCON:
--   voice_relay_create_channel <name> [cross_server:0|1]
--   voice_relay_remove_channel <id>
--   voice_relay_set_crossserver <id> <0|1>
--   voice_relay_list_channels

concommand.Add("voice_relay_create_channel", function(ply, _, args)
    -- Only allow from server console or superadmins
    if IsValid(ply) and not ply:IsSuperAdmin() then return end
    local name = args[1]
    if not name or name == "" then
        print("[voice-relay] Usage: voice_relay_create_channel <name> [cross_server:0|1]")
        return
    end
    local cross_server = (args[2] or "1") == "1"
    local id = next_channel_id
    next_channel_id = next_channel_id + 1
    channels[id] = { name = name, cross_server = cross_server }
    print("[voice-relay] Channel " .. id .. " created: " .. name .. " (cross_server=" .. tostring(cross_server) .. ")")
    broadcast_channel_list()
end)

concommand.Add("voice_relay_remove_channel", function(ply, _, args)
    if IsValid(ply) and not ply:IsSuperAdmin() then return end
    local id = tonumber(args[1])
    if not id or not channels[id] then
        print("[voice-relay] Usage: voice_relay_remove_channel <id>")
        return
    end
    local name = channels[id].name
    channels[id] = nil
    -- Remove all player subscriptions to this channel
    for _, state in pairs(player_channels) do
        if state.active == id then state.active = nil end
        state.passive[id] = nil
    end
    print("[voice-relay] Channel " .. id .. " removed: " .. name)
    broadcast_channel_list()
end)

concommand.Add("voice_relay_set_crossserver", function(ply, _, args)
    if IsValid(ply) and not ply:IsSuperAdmin() then return end
    local id = tonumber(args[1])
    local val = args[2]
    if not id or not channels[id] or not val then
        print("[voice-relay] Usage: voice_relay_set_crossserver <id> <0|1>")
        return
    end
    channels[id].cross_server = val == "1"
    print("[voice-relay] Channel " .. id .. " (" .. channels[id].name .. ") cross_server=" .. tostring(channels[id].cross_server))
    broadcast_channel_list()
end)

concommand.Add("voice_relay_list_channels", function(ply)
    if IsValid(ply) and not ply:IsSuperAdmin() then return end
    if table.Count(channels) == 0 then
        print("[voice-relay] No channels defined")
        return
    end
    for id, ch in pairs(channels) do
        print(string.format("  [%d] %s — %s", id, ch.name, ch.cross_server and "cross-server" or "local"))
    end
end)

-- ── Daemon connection ──────────────────────────────────────────────────────

-- Defer Connect to next tick to avoid double-init if autorun runs twice
timer.Simple(0, function()
    voice_relay.Connect(DAEMON_IP, DAEMON_PORT)
    print("[voice-relay] Addon loaded — daemon " .. DAEMON_IP .. ":" .. DAEMON_PORT)
end)
