--[[
    Voice Relay — Client-side cross-server voice PTT
    Hold M to transmit voice to other servers.
    Normal voice key (default V) remains local-only.
]]

local KEY_CROSS_VOICE = KEY_M
local wasPressed = false

hook.Add("Think", "__voice-relay_ptt", function()
    local pressed = input.IsKeyDown(KEY_CROSS_VOICE)
    if pressed == wasPressed then return end
    wasPressed = pressed

    if pressed then
        permissions.EnableVoiceChat(true)
        net.Start("voice-relay_cross")
        net.WriteBool(true)
        net.SendToServer()
    else
        permissions.EnableVoiceChat(false)
        net.Start("voice-relay_cross")
        net.WriteBool(false)
        net.SendToServer()
    end
end)
