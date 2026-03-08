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

    permissions.EnableVoiceChat(pressed)
    net.Start("voice-relay_cross")
    net.WriteBool(pressed)
    net.WriteUInt(0, 16)
    net.SendToServer()
end)
