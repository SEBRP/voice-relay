include("sv_channels.lua")
include("sv_cross_server_module.lua")
include("sv_routing.lua")
include("sh_bodygroups.lua")

AddCSLuaFile("sh_bodygroups.lua")
for _, filename in ipairs(file.Find("sebrp_comlink/cl_*.lua", "LUA")) do
    AddCSLuaFile("sebrp_comlink/" .. filename)
end