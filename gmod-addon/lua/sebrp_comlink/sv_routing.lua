
util.AddNetworkString("sebrp_funk_cross")
net.Receive("sebrp_funk_cross", function(_, ply)
    if not IsValid(ply) or ply:IsBot() then return end
    local enabled = net.ReadBool()
    local sid = ply:SteamID64()
    if not sid then return end

    if not enabled or not ch_id or not channels[ch_id] then
        sebrp_funk.CrossServerVoice(sid, false)
        return
    end

    -- Only relay to daemon if channel is cross-server
    if channels[ch_id].cross_server then
        sebrp_funk.CrossServerVoice(sid, true, ch_id)
    else
        -- Local-only channel — engine voice handles it, no daemon relay.
        -- But we still need to enable the microphone (client side handles that).
        sebrp_funk.CrossServerVoice(sid, false)
    end
end)


hook.Add("PlayerCanHearPlayersVoice", "__sebrp_funk_voice_routing", function(listener, talker)
    if not talker.cross_server_speaker then return end

    local ch_id = talker.cross_server_channel
    if not ch_id or ch_id == 0 then
        -- Legacy / no channel — let everyone hear
        return true, false
    end

    return false, false
end)

hook.Add("PlayerDisconnected", "__sebrp_funk_cross_cleanup", function(ply)
    if not IsValid(ply) or ply:IsBot() then return end
    local sid = ply:SteamID64()
    if sid then
        sebrp_funk.CrossServerVoice(sid, false)
    end
end)