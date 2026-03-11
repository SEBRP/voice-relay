--[[
    voice-relay — Cross-server voice relay addon
    Drop into garrysmod/lua/autorun/server/ alongside the voice-relay binary module.
    Configure DAEMON_IP / DAEMON_PORT below or via concommands.
]]

AddCSLuaFile("autorun/client/cl_voice-relay.lua")

local ok, err = pcall(require, "voice-relay")
if not ok then
    ErrorNoHalt("[voice-relay] Failed to load binary module: " .. tostring(err) .. "\n")
    return
end

if not voice_relay then
    ErrorNoHalt("[voice-relay] Binary module loaded but 'voice_relay' table not found\n")
    return
end

-- Read from environment variables when available (Docker / startup scripts),
-- fall back to hardcoded defaults.
local DAEMON_IP   = voice_relay.GetEnv("VOICE_RELAY_ADDR") or "127.0.0.1"
local DAEMON_PORT = tonumber(voice_relay.GetEnv("VOICE_RELAY_PORT")) or 4000

voice_relay.Connect(DAEMON_IP, DAEMON_PORT)

-- Cross-server voice PTT net message
util.AddNetworkString("voice-relay_cross")

net.Receive("voice-relay_cross", function(_, ply)
    if not IsValid(ply) or ply:IsBot() then return end
    local enabled = net.ReadBool()
    local channel = net.ReadUInt(16)
    local sid = ply:SteamID64()
    if sid then
        voice_relay.CrossServerVoice(sid, enabled, channel)
    end
end)

hook.Add("PlayerDisconnected", "__voice-relay_cross_cleanup", function(ply)
    if not IsValid(ply) or ply:IsBot() then return end
    local sid = ply:SteamID64()
    if sid then
        voice_relay.CrossServerVoice(sid, false)
    end
end)

hook.Add("PlayerCanHearPlayersVoice", "__voice-relay_voice_routing", function(listener, talker)
    -- talker.voice_relay_channel
    if talker.voice_relay_speaker then
        return true, false
    end
end)

print("[voice-relay] Addon loaded — daemon " .. DAEMON_IP .. ":" .. DAEMON_PORT)
