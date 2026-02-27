# voice-relay — Inter-Server Voice Chat for Garry's Mod

A system for relaying player voice chat between multiple Garry's Mod servers in real time. Players on one server can be heard by players on another, enabling cross-server voice communication.

Built in Rust. Rewrite of the original [gm_8bit](gm_8bit/) C++ module.

## Architecture

```
┌──────────────┐  UDP   ┌──────────────────┐  UDP   ┌──────────────┐
│  Gmod Server │ ─────▶ │                  │ ─────▶ │  Gmod Server │
│  (voice-relay-rs) │        │  voice-relay-daemon   │        │  (voice-relay-rs) │
│              │ ◀───── │                  │ ◀───── │              │
└──────────────┘        └──────────────────┘        └──────────────┘
        │                       │                          │
        └───────────────────────┴──────────────────────────┘
                      voice-relay-protocol (shared)
```

Each Gmod server runs the **voice-relay-rs** binary module, which intercepts voice packets from the engine and sends them over UDP to a central **voice-relay-daemon-rs** relay server. The daemon forwards every voice packet to all other connected servers. Both sides share the wire protocol defined in **voice-relay-protocol**.

## Crates

### `voice-relay-protocol`

Shared library crate — the single source of truth for the wire format used between the module and the daemon. No runtime dependencies.

**Defines:**
- Packet framing: `[4B magic "GM8B"] [1B version] [1B type] [payload...]`
- `PacketType` enum: `Voice`, `Heartbeat`, `Disconnect`
- Header construction and validation helpers
- Voice payload layout: `[8B SteamID64 LE] [raw voice data]`

### `voice-relay-rs`

Garry's Mod binary module (`cdylib`) loaded by the server at runtime via `require("voice-relay-rs")`. Hooks the engine's internal `SV_BroadcastVoiceData` function to intercept every outgoing voice packet.

**How it works:**
1. On load, opens the `engine` shared library and locates `SV_BroadcastVoiceData` and `CGameClient::IsHearingClient` (via symbol lookup on Linux, signature scanning on Windows)
2. Installs detours on both functions
3. The `SV_BroadcastVoiceData` hook intercepts every voice broadcast, reads the speaker's SteamID64 directly from the `IClient` object (anti-spoof), wraps the SteamID + voice data in the `voice-relay-protocol` frame, and sends it via UDP to the configured daemon address
4. The `IsHearingClient` hook intercepts voice routing decisions — for normal player voice it passes through to the engine, for bot-injected daemon voice all connected players hear the remote speaker
5. Calls the original engine functions so local voice chat still works normally
6. Sends heartbeat packets to the daemon every 60 seconds to stay registered

**Lua API** (exposed under the global `eightbit` table):
| Function | Description |
|---|---|
| `eightbit.Connect(ip, port)` | Connect to daemon, open bidirectional UDP socket, start receiver, heartbeat, and bot management |
| `eightbit.IsConnected()` | Check if currently connected to a daemon |
| `eightbit.CrossServerVoice(steamid64, enabled)` | Enable/disable cross-server voice relay for a player (called from net message handler) |

The module internally manages a relay bot (NextBot) for voice injection — it spawns the bot when real players are present and removes it when the server empties.

**Cross-server PTT:** Normal voice key (V) is local-only. Players hold **M** to transmit cross-server — the client-side script uses `permissions.EnableVoiceChat` to activate the microphone and sends a net message to the server, which gates the relay hook.

### `voice-relay-daemon-rs`

Standalone relay daemon. Receives voice packets from any number of Gmod servers and redistributes them to all other connected servers.

**How it works:**
1. Binds a UDP socket on a configurable port (default `4000`) using an async tokio runtime
2. Auto-registers servers on first valid packet — no manual configuration needed
3. When a voice packet arrives from server A, it is forwarded verbatim to servers B, C, D, … (replies go to the exact source address)
4. Servers that stop sending packets are automatically removed after 90 seconds (via a proper async interval timer)
5. Servers send `Heartbeat` packets every 60 seconds to stay registered
6. Servers can send a `Disconnect` packet for immediate deregistration

**Terminal UI** (ratatui):
- **Top panel** — live connections table showing address, time since last packet (color-coded), and total packets relayed
- **Bottom panel** — scrolling log with color-coded messages (green for connections, yellow for timeouts, red for errors)
- Press `q` or `Esc` to quit

**Usage:**
```bash
# Default port 4000
./voice-relay-daemon-rs

# Custom port
./voice-relay-daemon-rs 5000
```

## Features

- **Cross-server voice chat** — players on different Gmod servers hear each other in real time
- **Dedicated PTT keybind** — normal voice key stays local-only; hold M for cross-server voice via `permissions.EnableVoiceChat`
- **Zero-config peer discovery** — servers auto-register with the daemon on first packet, no IP allowlists or config files
- **Anti-spoof SteamID** — the module reads the SteamID from the server-side `IClient` object, not from client-supplied data
- **Per-listener voice routing** — the `IsHearingClient` hook allows all connected players to hear remote speakers via the relay bot
- **Non-intrusive hooking** — detours call the original engine functions after processing, so local voice chat is unaffected
- **Automatic heartbeat** — the module sends heartbeat packets to the daemon every 60 seconds
- **Bot lifecycle management** — the relay bot is only spawned when players are on the server, avoiding hibernation kicks
- **Cross-platform** — Windows (x86 + x64 via signature scanning) and Linux (x64 via symbol lookup)
- **Multiple signature fallbacks** — several IDA-style patterns per platform to support different Source engine builds
- **Shared wire protocol** — both sides link against `voice-relay-protocol`, eliminating protocol drift
- **Versioned framing** — magic bytes + version byte allow future protocol evolution without silent breakage
- **Automatic stale peer cleanup** — servers that go silent for 90s are deregistered
- **Graceful disconnect** — servers can send an explicit disconnect packet for immediate removal
- **Live terminal dashboard** — the daemon displays connections and logs in a ratatui-based TUI
- **Runtime Lua configuration** — daemon address and ports can be configured at runtime from Gmod Lua via a single `Connect` call
- **Minimal dependencies** — the protocol crate has zero deps; the module uses only `gmod` + `lazy_static`; the daemon uses `tokio` + `ratatui` + `crossterm`
- **Release-optimized** — both binaries are built with LTO; the daemon binary is stripped

## Building

**Protocol + Daemon** (any platform):
```bash
cd voice-relay-daemon-rs
cargo build --release
```

**Gmod module** (must target the server's platform):
```bash
cd voice-relay-rs
# Linux server
cargo build --release --target x86_64-unknown-linux-gnu
# Windows server (32-bit)
cargo build --release --target i686-pc-windows-msvc
# Windows server (64-bit)
cargo build --release --target x86_64-pc-windows-msvc
```

> **Note:** `voice-relay-rs` requires Rust nightly (for the `C-unwind` ABI).

## Docker

The daemon can be deployed as a Docker container:

```bash
# Build and run with docker compose
cd voice-relay-daemon-rs
docker compose up -d

# Or build manually from project root
docker build -f voice-relay-daemon-rs/Dockerfile -t voice-relay-daemon .
docker run -d -p 4000:4000/udp voice-relay-daemon
```

A pre-built Docker image tarball (`voice-relay-daemon-docker.tar.gz`) is attached to each GitHub release. Load it with:

```bash
docker load < voice-relay-daemon-docker.tar.gz
docker run -d -p 4000:4000/udp voice-relay-daemon
```

## License

See individual crate directories.
