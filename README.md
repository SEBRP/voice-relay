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
1. On load, opens the `engine` shared library and locates `SV_BroadcastVoiceData` (via symbol lookup on Linux, signature scanning on Windows)
2. Installs a detour (function hook) that intercepts every voice broadcast
3. For each voice packet, reads the speaker's SteamID64 directly from the `IClient` object (anti-spoof — ignores the client-supplied SteamID)
4. Wraps the SteamID + voice data in the `voice-relay-protocol` frame and sends it via UDP to the configured daemon address
5. Calls the original engine function so local voice chat still works normally

**Lua API** (exposed under the global `eightbit` table):
| Function | Description |
|---|---|
| `eightbit.SetBroadcastIP(ip)` | Set the daemon's IP address |
| `eightbit.SetBroadcastPort(port)` | Set the daemon's UDP port |
| `eightbit.EnableBroadcast(bool)` | Enable or disable voice relay |
| `eightbit.GetBroadcastIP()` | Get the current target IP |
| `eightbit.GetBroadcastPort()` | Get the current target port |
| `eightbit.IsBroadcasting()` | Check if relay is active |

### `voice-relay-daemon-rs`

Standalone relay daemon. Receives voice packets from any number of Gmod servers and redistributes them to all other connected servers.

**How it works:**
1. Binds a UDP socket on a configurable port (default `4000`)
2. Auto-registers servers on first valid packet — no manual configuration needed
3. When a voice packet arrives from server A, it is forwarded verbatim to servers B, C, D, …
4. Servers that stop sending packets are automatically removed after 30 seconds
5. Servers can send `Heartbeat` packets to stay registered without voice traffic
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
- **Zero-config peer discovery** — servers auto-register with the daemon on first packet, no IP allowlists or config files
- **Anti-spoof SteamID** — the module reads the SteamID from the server-side `IClient` object, not from client-supplied data
- **Non-intrusive hooking** — the detour calls the original engine function after relaying, so local voice chat is unaffected
- **Cross-platform** — Windows (x86 + x64 via signature scanning) and Linux (x64 via symbol lookup)
- **Multiple signature fallbacks** — several IDA-style patterns per platform to support different Source engine builds
- **Shared wire protocol** — both sides link against `voice-relay-protocol`, eliminating protocol drift
- **Versioned framing** — magic bytes + version byte allow future protocol evolution without silent breakage
- **Automatic stale peer cleanup** — servers that go silent for 30s are deregistered
- **Graceful disconnect** — servers can send an explicit disconnect packet for immediate removal
- **Live terminal dashboard** — the daemon displays connections and logs in a ratatui-based TUI
- **Runtime Lua configuration** — broadcast target and toggle can be changed at runtime from Gmod Lua without reloading the module
- **Minimal dependencies** — the protocol crate has zero deps; the module uses only `gmod` + `lazy_static`; the daemon uses only `ratatui` + `crossterm`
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

## License

See individual crate directories.
