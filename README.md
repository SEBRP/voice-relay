# voice-relay — Cross-Server Voice Chat for Garry's Mod

Real-time voice relay between multiple Garry's Mod servers. Players on one server are heard by players on another — each remote speaker gets their own in-game bot that plays back their voice.

Built in Rust. ~2,400 lines across 3 crates + 84 lines of Lua. Production-ready on Linux, experimental on Windows.

## Architecture

```
┌──────────────────┐         ┌────────────────────┐         ┌──────────────────┐
│   Gmod Server A  │  UDP    │                    │  UDP    │   Gmod Server B  │
│   (voice-relay-rs)    │ ──────▶ │   voice-relay-daemon    │ ──────▶ │   (voice-relay-rs)    │
│                  │ ◀────── │   (Docker / TUI)   │ ◀────── │                  │
└──────────────────┘         └────────────────────┘         └──────────────────┘
         │                          │                              │
         └──────────────────────────┴──────────────────────────────┘
                          voice-relay-protocol (shared)
```

**voice-relay-rs** hooks `SV_BroadcastVoiceData` on each Gmod server to intercept outgoing voice. Packets are framed with the shared wire protocol and sent over UDP to **voice-relay-daemon**, which relays them to every other connected server. On the receiving side, per-speaker NextBots are spawned automatically for voice playback. The wire format is defined once in **voice-relay-protocol** and linked by both sides.

## Crates

### `voice-relay-protocol`

Shared library crate — single source of truth for the wire format. Zero runtime dependencies.

- **Framing:** `[4B magic "GM8B"] [1B version] [1B type] [payload...]`
- **Packet types:** `Voice` (0x01), `Heartbeat` (0x02), `Disconnect` (0x03), `DaemonHeartbeat` (0x04)
- **Voice payload:** `[8B SteamID64 LE] [raw voice data]`
- **Shared constants:** `MAX_PACKET_SIZE` (8192), `HEADER_SIZE`, `STEAMID_SIZE`
- **Utilities:** `validate_header()` (with `HeaderError::VersionMismatch`), `build_header()`, `epoch_secs()`

### `voice-relay-rs`

Garry's Mod binary module (`cdylib`) loaded via `require("voice-relay-rs")`.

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

**Lua API** (global `eightbit` table):

| Function | Description |
|---|---|
| `eightbit.Connect(ip, port)` | Connect to daemon — opens socket, starts receiver, heartbeat, bot management |
| `eightbit.IsConnected()` | Whether the daemon is currently reachable |
| `eightbit.CrossServerVoice(steamid64, enabled)` | Enable/disable cross-server voice relay for a player |
| `eightbit.SetDebug(enabled)` | Toggle verbose debug logging |
| `eightbit.GetDebug()` | Check if debug logging is enabled |

**Cross-server PTT:** Normal voice key (V) stays local-only. Hold **M** to transmit cross-server — the client Lua activates the microphone via `permissions.EnableVoiceChat` and notifies the server, which gates the relay.

**Platform support:**

| Platform | Engine discovery | Notes |
|---|---|---|
| Linux x86 | `dlsym` + ELF32 `.symtab` fallback | Production-ready |
| Linux x64 | `dlsym` + ELF64 `.symtab` fallback | Production-ready |
| Windows x86 | Sig scan (3 patterns) + `thiscall` | Experimental — sigs unverified |
| Windows x64 | Sig scan (1 pattern) + C ABI | Experimental — sigs unverified |

### `voice-relay-daemon-rs`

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

**File logging:** All events written to `YYYY/MM/DD.log` with `[HH:MM:SS] [LEVEL]` timestamps. Directory configurable via `VOICE_RELAY_LOG_DIR` (default `/var/log/voice-relay`), mounted as `./logs` in docker-compose.

```bash
./voice-relay-daemon-rs          # default port 4000
./voice-relay-daemon-rs 5000     # custom port
```

## Building

**Daemon** (any platform):
```bash
cd voice-relay-daemon-rs
cargo build --release
```

**Gmod module** (must target the server's OS — requires Rust nightly):
```bash
cd voice-relay-rs
cargo build --release --target i686-unknown-linux-gnu         # Linux 32-bit
cargo build --release --target x86_64-unknown-linux-gnu       # Linux 64-bit
cargo build --release --target i686-pc-windows-msvc           # Windows 32-bit
cargo build --release --target x86_64-pc-windows-msvc         # Windows 64-bit
```

## Docker

```bash
# docker compose (includes log volume mount)
cd voice-relay-daemon-rs
docker compose up -d

# Attach to TUI / detach without stopping
docker attach voice-relay-daemon
# Ctrl+P, Ctrl+Q

# Or build manually
docker build -f voice-relay-daemon-rs/Dockerfile -t voice-relay-daemon .
docker run -d -p 4000:4000/udp -v ./logs:/var/log/voice-relay voice-relay-daemon
```

Pre-built image tarballs (`voice-relay-daemon-docker.tar.gz`) are attached to GitHub releases:
```bash
docker load < voice-relay-daemon-docker.tar.gz
docker run -d -p 4000:4000/udp -v ./logs:/var/log/voice-relay voice-relay-daemon
```

## License

See individual crate directories.
