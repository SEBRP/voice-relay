local KEY_CROSS_VOICE = KEY_M
local wasPressed = false

hook.Add("Think", "__voice-relay_ptt", function()
    local pressed = input.IsKeyDown(KEY_CROSS_VOICE)
    if pressed == wasPressed then return end
    wasPressed = pressed

    permissions.EnableVoiceChat(pressed)
    net.Start("voice-relay_cross")
    net.WriteBool(pressed)
    net.SendToServer()
end)