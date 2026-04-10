# voice_relay — Cross-Server Voice Chat for Garry's Mod

Real-time voice relay between multiple Garry's Mod servers. Players on one server are heard by players on another — each remote speaker gets their own in-game bot that plays back their voice.

Built in Rust. ~2,400 lines across 3 crates + 84 lines of Lua. Production-ready on Linux, experimental on Windows.

## Architecture

```log
┌──────────────────┐         ┌────────────────────┐         ┌──────────────────┐
│   Gmod Server A  │  UDP    │                    │  UDP    │   Gmod Server B  │
│   (voice-relay)  │ ──────▶ │   daemon          │ ──────▶ │   (voice-relay)  │
│                  │ ◀────── │   (Docker / TUI)   │ ◀────── │                 │
└──────────────────┘         └────────────────────┘         └──────────────────┘
         │                          │                              │
         └──────────────────────────┴──────────────────────────────┘
                          protocol (shared)
```

**voice_relay** hooks `SV_BroadcastVoiceData` on each Gmod server to intercept outgoing voice. Packets are framed with the shared wire protocol and sent over UDP to **daemon**, which relays them to every other connected server. On the receiving side, per-speaker NextBots are spawned automatically for voice playback. The wire format is defined once in **protocol** and linked by both sides.

## Crates

### [`protocol`](protocol/)

Shared library crate — single source of truth for the wire format. See [protocol/README.md](protocol/README.md) for wire format, packet types, and exports.

### [`voice_relay`](module/)

Garry's Mod binary module (`cdylib`) loaded via `require("voice_relay")`. See [module/README.md](module/README.md) for Lua API, build targets, and platform support.

**Voice sending:**

1. Opens the `engine` shared library and locates `SV_BroadcastVoiceData` (symbol lookup on Linux, sig scan on Windows)
2. Installs a detour — the hook reads the speaker's SteamID64 directly from the engine's `IClient` object (anti-spoof), wraps it with the voice data in a protocol frame, and sends it to the daemon
3. Calls the original function so local voice still works

**Voice receiving:**

1. UDP receiver thread validates incoming packets and enqueues voice data
2. Per-speaker NextBots are spawned automatically (up to 20) — each remote speaker gets their own bot
3. A `PlayerCanHearPlayersVoice` Lua hook routes remote audio to all connected players
4. Voice is injected through the engine's original `SV_BroadcastVoiceData` via the stored detour

**Reliability:**

- 60-second heartbeats to the daemon, 90-second liveness check on `DaemonHeartbeat` responses
- Immediate disconnect detection when daemon sends a `Disconnect` packet (graceful shutdown)
- Auto-reconnect: after 120 seconds of lost contact, switches to 30-second reconnect cadence
- `IsConnected()` reflects actual daemon reachability at all times

**Bot management:**

- Spawned on first voice from a remote speaker, removed after 5 minutes idle
- Pending bots validated against the engine's `IClient` — retried up to 3 times
- Slot-stolen detection: if a bot's engine SteamID changes, it's removed and respawned
- All bots removed when the last real player disconnects

**Cross-server PTT:** Normal voice key (V) stays local-only. Hold **M** to transmit cross-server — the client Lua activates the microphone via `permissions.EnableVoiceChat` and notifies the server, which gates the relay.

### [`daemon`](daemon/)

Standalone async relay daemon (tokio). Receives voice packets from any number of Gmod servers and redistributes them to all others.

**How it works:**

1. Binds UDP on a configurable port (default `4000`)
2. Auto-registers servers on first valid packet — zero configuration
3. Voice packets from server A are forwarded verbatim to B, C, D, …
4. Stale servers removed after 90 seconds of silence
5. `Disconnect` packets trigger immediate deregistration
6. `DaemonHeartbeat` sent to all peers every 60 seconds
7. `Ctrl+C` sends `Disconnect` to all peers, then exits cleanly

**Terminal UI** (ratatui):

- **Connections table** — address, time since last packet (color-coded), packets relayed
- **Log panel** — timestamped, color-coded scrolling log
- **Status bar** — log level buttons, keybind hints, Docker detach instructions
- 3-tier log filter: **Info** → **Heartbeat** → **Verbose** (press `1`/`2`/`3` or `Tab`)

**File logging:** All events written to `/var/voice-relay/logs/YYYY/MM/DD.log` with `[HH:MM:SS] [LEVEL]` timestamps. Mounted as a named volume in docker-compose.

```bash
./daemon          # default port 4000
./daemon 5000     # custom port
```

Standalone async relay daemon (tokio). See [daemon/README.md](daemon/README.md) for usage, Docker, TUI, and file logging docs.

### [`gmod-addon`](gmod-addon/)

Lua addon for the Garry's Mod server. Handles cross-server PTT keybinding and voice relay integration.

## Building

**Daemon** (any platform):

```bash
cd daemon
cargo build --release
```

**Gmod module** (must target the server's OS — requires Rust nightly):

```bash
cd module
cargo build --release --target i686-unknown-linux-gnu         # Linux 32-bit
cargo build --release --target x86_64-unknown-linux-gnu       # Linux 64-bit
cargo build --release --target i686-pc-windows-msvc           # Windows 32-bit
cargo build --release --target x86_64-pc-windows-msvc         # Windows 64-bit
```

## Docker

```bash
docker build -f daemon/Dockerfile -t daemon .
docker run -d -p 4000:4000/udp -v voice-relay-logs:/var/voice-relay/logs daemon
```

Docker Image is uploaded to github registry

```bash
docker load < daemon-docker.tar.gz
docker run -d -p 4000:4000/udp -v voice-relay-logs:/var/voice-relay/logs daemon
```
