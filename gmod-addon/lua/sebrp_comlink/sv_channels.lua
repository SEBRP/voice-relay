local ANNOUNCEMENT_CHANNEL = 0
local TEAM_CHANNEL = 1
local TICKET_CHANNEL = 31
local BASE_CHANNEL = 301
local MEDICAL_CHANNEL = 501
local TECHNICAL_CHANNEL = 601
local VEHICLE_CHANNEL = 701
local SQUAD_CHANNEL = 1000
local GLOBAL_CHANNEL = 10000
local OPEN_CHANNEL = 20000

SEB_COMLINK = SEB_COMLINK or {
    [ANNOUNCEMENT_CHANNEL] = {
        ["new"] = function()
            local channel = SEB_COMLINK.CreateChannel()
            channel.isGlobal = true/false
            channel:SetChannelID(self:GenerateNewChannelID())
        end,
        ["channels"] = {},
    },
    [TEAM_CHANNEL] = {},
    [TICKET_CHANNEL] = {},
    [BASE_CHANNEL] = {},
    [MEDICAL_CHANNEL] = {},
    [TECHNICAL_CHANNEL] = {},
    [VEHICLE_CHANNEL] = {},
    [SQUAD_CHANNEL] = {},
    [GLOBAL_CHANNEL] = {},
    [OPEN_CHANNEL] = {},
}

SEB_COMLINK.ENUMS = {
    ANNOUNCEMENT_CHANNEL,
    TEAM_CHANNEL,
    TICKET_CHANNEL,
    BASE_CHANNEL,
    MEDICAL_CHANNEL,
    TECHNICAL_CHANNEL,
    VEHICLE_CHANNEL,
    SQUAD_CHANNEL,
    GLOBAL_CHANNEL,
    OPEN_CHANNEL,
}

local channelmeta = {}
channelmeta.__index = channelmeta
channelmeta.channels = {}
channelmeta.isCrossServer = true/false
channelmeta.ShortRangeCanJoin = true/false


function channelmeta:new()

end

function channelmeta:Remove(ChannelID)
end

function channelmeta:GenerateNewID()
    return GeneratedChannelID
end

function channelmeta:GetChannels()
    return self.channels
end

setmetatable()

function SEB_COMLINK.FindChannelByID(ChannelID)
    return Channel / false
end

SEB_COMLINK.Channels = {}

SEB_COMLINK.META = SEB_COMLINK.META or {}
SEB_COMLINK.META.__index = SEB_COMLINK.META

function SEB_COMLINK.META:SetChannelID(ChannelID)
    return self
end

function SEB_COMLINK.META:GetChannelID()
    return ChannelID
end

function SEB_COMLINK.CreateChannel()
    return Channel
end

SEB_COMLINK.TeamChannel = {
    new = function(isGlobal)
        return Channel
    end,
    [1] = TeamChannel
}
function SEB_COMLINK.InitializeChannels()

end

function SEB_COMLINK.GetAccessibleChannels(Player)
    return AccessibleChannels
end

function SEB_COMLINK.SendAccesibleChannels(Player)
    net.Start()
    net.WriteTable(AccessibleChannels)
    net.Send(Player)
end