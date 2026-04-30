# gmod-addon

Garry's Mod addon for cross-server voice relay. Loads the `voice_relay` binary module, connects to the daemon, and manages the PTT keybind.

## Installation

1. Place the `voice_relay` binary module in `garrysmod/lua/bin/` (see [module/README.md](../module/README.md) for build targets).
2. Drop this addon into `garrysmod/addons/` or copy the `lua/` tree into `garrysmod/lua/`.

## Configuration

The daemon address is read from environment variables with hardcoded fallbacks:

| Variable | Default | Description |
| --- | --- | --- |
| `VOICE_RELAY_ADDR` | `127.0.0.1` | Daemon IP |
| `VOICE_RELAY_PORT` | `4000` | Daemon port |

Set these in your Docker Compose or server startup script.

## How it works

**Server (`autorun/server/multi_server_voice.lua`):**

- Loads the binary module and connects to the daemon on startup
- Receives `voice-relay_cross` net messages from clients — calls `voice_relay.CrossServerVoice(sid64, enabled, channel)` to register/unregister a player as a cross-server speaker
- Cleans up on `PlayerDisconnected`
- `PlayerCanHearPlayersVoice` — bots spawned by the module have `talker.cross_server_speaker` (SteamID64 string) and `talker.cross_server_channel` (uint16) set; use these to route incoming cross-server audio to the right listeners

**Client (`autorun/client/multi_server_voice.lua`):**

- Hold **M** to transmit cross-server — activates the microphone via `permissions.EnableVoiceChat` and sends a `voice-relay_cross` net message with the channel
- Release **M** to stop
- Normal voice key (**V**) stays local-only and is unaffected
