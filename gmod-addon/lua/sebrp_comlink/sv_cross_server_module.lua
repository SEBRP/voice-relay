if sebrp_funk then return end

local ok, err = pcall(require, "sebrp_funk")
if not ok then
    ErrorNoHalt("[sebrp_funk] Failed to load binary module: " .. tostring(err) .. "\n")
    return
elseif not sebrp_funk then
    ErrorNoHalt("[sebrp_funk] Binary module loaded but 'sebrp_funk' table not found\n")
    return
end

local DAEMON_IP   = sebrp_funk.GetEnv("VOICE_RELAY_ADDR") or "127.0.0.1"
local DAEMON_PORT = tonumber(sebrp_funk.GetEnv("VOICE_RELAY_PORT")) or 4000

timer.Simple(1, function()
    sebrp_funk.Connect(DAEMON_IP, DAEMON_PORT)
    print("[sebrp_funk] Addon loaded — daemon " .. DAEMON_IP .. ":" .. DAEMON_PORT)
end)