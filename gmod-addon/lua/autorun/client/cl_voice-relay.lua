--[[
    Voice Relay — Client-side radio channel UI + cross-server PTT
    Hold M to transmit voice on your active radio channel.
    Press F7 to open the channel selection panel.
]]

-- ── State ──────────────────────────────────────────────────────────────────

local KEY_CROSS_VOICE = KEY_M
local KEY_OPEN_UI = KEY_F7
local wasPressed = false

-- Synced from server
local channels = {}        -- { [id] = { name, cross_server } }
local active_channel = 0   -- 0 = none
local passive_channels = {} -- { [id] = true }

-- ── Net: sync from server ──────────────────────────────────────────────────

net.Receive("voice-relay_sync", function()
    channels = {}
    local count = net.ReadUInt(8)
    for _ = 1, count do
        local id = net.ReadUInt(16)
        local name = net.ReadString()
        local cross_server = net.ReadBool()
        channels[id] = { name = name, cross_server = cross_server }
    end
    active_channel = net.ReadUInt(16)
    passive_channels = {}
    local passive_count = net.ReadUInt(8)
    for _ = 1, passive_count do
        local id = net.ReadUInt(16)
        passive_channels[id] = true
    end
end)

-- ── PTT ────────────────────────────────────────────────────────────────────

hook.Add("Think", "__voice-relay_ptt", function()
    local pressed = input.IsKeyDown(KEY_CROSS_VOICE)
    if pressed == wasPressed then return end
    wasPressed = pressed

    if active_channel == 0 then return end

    permissions.EnableVoiceChat(pressed)
    net.Start("voice-relay_cross")
    net.WriteBool(pressed)
    net.SendToServer()
end)

-- ── UI ─────────────────────────────────────────────────────────────────────

local function OpenChannelPanel()
    if IsValid(VOICE_RELAY_PANEL) then VOICE_RELAY_PANEL:Remove() end

    local frame = vgui.Create("DFrame")
    frame:SetTitle("Radio Channels")
    frame:SetSize(320, 400)
    frame:Center()
    frame:MakePopup()
    frame:SetDeleteOnClose(true)
    VOICE_RELAY_PANEL = frame

    local scroll = vgui.Create("DScrollPanel", frame)
    scroll:Dock(FILL)
    scroll:DockMargin(4, 4, 4, 4)

    local sorted = {}
    for id, ch in pairs(channels) do
        table.insert(sorted, { id = id, name = ch.name, cross_server = ch.cross_server })
    end
    table.sort(sorted, function(a, b) return a.id < b.id end)

    if #sorted == 0 then
        local lbl = vgui.Create("DLabel", scroll)
        lbl:Dock(TOP)
        lbl:DockMargin(4, 8, 4, 4)
        lbl:SetText("No channels available.\nAsk an admin to create channels.")
        lbl:SetAutoStretchVertical(true)
        lbl:SetWrap(true)
        return
    end

    for _, ch in ipairs(sorted) do
        local is_active = active_channel == ch.id
        local is_passive = passive_channels[ch.id] == true

        local pnl = vgui.Create("DPanel", scroll)
        pnl:Dock(TOP)
        pnl:DockMargin(0, 2, 0, 2)
        pnl:SetTall(48)
        pnl.Paint = function(self, w, h)
            local bg = Color(40, 40, 40, 255)
            if is_active then
                bg = Color(30, 80, 30, 255)
            elseif is_passive then
                bg = Color(30, 50, 80, 255)
            end
            draw.RoundedBox(4, 0, 0, w, h, bg)
        end

        -- Channel name + scope label
        local scope = ch.cross_server and "cross-server" or "local"
        local lbl = vgui.Create("DLabel", pnl)
        lbl:SetPos(8, 4)
        lbl:SetText(ch.name .. "  [" .. scope .. "]")
        lbl:SizeToContents()

        -- Status label
        local status = "Not joined"
        if is_active then status = "ACTIVE (transmit + receive)"
        elseif is_passive then status = "Passive (receive only)" end
        local slbl = vgui.Create("DLabel", pnl)
        slbl:SetPos(8, 24)
        slbl:SetText(status)
        slbl:SetColor(Color(180, 180, 180))
        slbl:SizeToContents()

        -- Buttons
        local bx = 200

        if not is_active then
            local btn = vgui.Create("DButton", pnl)
            btn:SetPos(bx, 4)
            btn:SetSize(56, 18)
            btn:SetText("Active")
            btn.DoClick = function()
                net.Start("voice-relay_join")
                net.WriteUInt(ch.id, 16)
                net.WriteBool(true)
                net.SendToServer()
                -- Optimistic update
                active_channel = ch.id
                passive_channels[ch.id] = nil
                frame:Remove()
                timer.Simple(0.1, OpenChannelPanel)
            end
            bx = bx + 60
        end

        if not is_passive and not is_active then
            local btn = vgui.Create("DButton", pnl)
            btn:SetPos(bx, 4)
            btn:SetSize(56, 18)
            btn:SetText("Passive")
            btn.DoClick = function()
                net.Start("voice-relay_join")
                net.WriteUInt(ch.id, 16)
                net.WriteBool(false)
                net.SendToServer()
                passive_channels[ch.id] = true
                frame:Remove()
                timer.Simple(0.1, OpenChannelPanel)
            end
        end

        if is_active or is_passive then
            local btn = vgui.Create("DButton", pnl)
            btn:SetPos(bx, 4)
            btn:SetSize(56, 18)
            btn:SetText("Leave")
            btn:SetColor(Color(255, 100, 100))
            btn.DoClick = function()
                net.Start("voice-relay_leave")
                net.WriteUInt(ch.id, 16)
                net.SendToServer()
                if is_active then active_channel = 0 end
                passive_channels[ch.id] = nil
                frame:Remove()
                timer.Simple(0.1, OpenChannelPanel)
            end
        end
    end
end

hook.Add("Think", "__voice-relay_ui_keybind", function()
    if input.IsKeyDown(KEY_OPEN_UI) and not IsValid(VOICE_RELAY_PANEL) then
        OpenChannelPanel()
    end
end)

-- Console command alternative
concommand.Add("voice_relay_channels", function() OpenChannelPanel() end)
