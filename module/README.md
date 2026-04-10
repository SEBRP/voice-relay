# voice_relay

Garry's Mod binary module (`cdylib`) for cross-server voice chat. Hooks `SV_BroadcastVoiceData` in the Source engine to intercept and relay voice packets via UDP.

See the [root README](../README.md) for full architecture, Lua API, bot management, and deployment docs.

## Platform support

| Platform | Engine discovery | Status |
| --- | --- | --- |
| Linux x86 | `dlsym` + ELF32 `.symtab` fallback | Production-ready |
| Linux x64 | `dlsym` + ELF64 `.symtab` fallback | Production-ready |
| Windows x86 | Sig scan + `thiscall` | Not Implemented |
| Windows x64 | Sig scan + C ABI | Not Implemented |

> Windows has no Voice Send Implementation, voice can only be heard locally on the same server

## Building

Requires **Rust nightly** (pinned in `rust-toolchain.toml`).

| Target | Command | Output file | Rename to |
| --- | --- | --- | --- |
| win32 | `cargo build --release --target i686-pc-windows-msvc` | `target/i686-pc-windows-msvc/debug/gmsv_voice_relay.dll` | `gmsv_voice_relay_win32.dll` |
| win64 | `cargo build --release --target x86_64-pc-windows-msvc` | `target/x86_64-pc-windows-msvc/debug/gmsv_voice_relay.dll` | `gmsv_voice_relay_win64.dll` |
| linux32 | `cargo build --release --target i686-unknown-linux-gnu` | `target/i686-unknown-linux-gnu/debug/libgmsv_voice_relay.so` | `gmsv_voice_relay_linux.dll` |
| linux64 | `cargo build --release --target x86_64-unknown-linux-gnu` | `target/x86_64-unknown-linux-gnu/debug/libgmsv_voice_relay.so` | `gmsv_voice_relay_linux64.dll` |

Rename the output file and place it in `garrysmod/lua/bin/`:

> Linux `.so` files are renamed to `.dll` — this is expected by Garry's Mod.

## Lua API

```lua
require("voice_relay")

voice_relay.Connect("127.0.0.1", 4000)    -- connect to daemon
voice_relay.IsConnected()                  -- true/false
voice_relay.CrossServerVoice(sid64, true)  -- enable relay for a player
voice_relay.SetDebug(true)                 -- toggle verbose logging
voice_relay.GetDebug()                     -- check debug state
voice_relay.GetStats()                     -- returns table with connection/relay stats
voice_relay.DumpIClient()                  -- debug dump of IClient data
voice_relay.GetEnv(key)                    -- read an environment variable
```
