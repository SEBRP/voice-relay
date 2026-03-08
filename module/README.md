# voice_relay

Garry's Mod binary module (`cdylib`) for cross-server voice chat. Hooks `SV_BroadcastVoiceData` in the Source engine to intercept and relay voice packets via UDP.

See the [root README](../README.md) for full architecture, Lua API, bot management, and deployment docs.

## Building

Requires **Rust nightly** (pinned in `rust-toolchain.toml`).

```bash
cargo build --release --target i686-unknown-linux-gnu         # Linux 32-bit
cargo build --release --target x86_64-unknown-linux-gnu       # Linux 64-bit
cargo build --release --target i686-pc-windows-msvc           # Windows 32-bit
cargo build --release --target x86_64-pc-windows-msvc         # Windows 64-bit
```

Output goes to `target/<target>/release/`. Rename to Garry's Mod convention and place in `garrysmod/lua/bin/`:

| Target | Filename |
|---|---|
| Linux 32-bit | `gmsv_voice_relay_linux.dll` |
| Linux 64-bit | `gmsv_voice_relay_linux64.dll` |
| Windows 32-bit | `gmsv_voice_relay_win32.dll` |
| Windows 64-bit | `gmsv_voice_relay_win64.dll` |

## Lua API

```lua
require("voice_relay")

voice_relay.Connect("127.0.0.1", 4000)    -- connect to daemon
voice_relay.IsConnected()                  -- true/false
voice_relay.CrossServerVoice(sid64, true)  -- enable relay for a player
voice_relay.SetDebug(true)                 -- toggle verbose logging
voice_relay.GetDebug()                     -- check debug state
```

## Platform support

| Platform | Engine discovery | Status |
|---|---|---|
| Linux x86 | `dlsym` + ELF32 `.symtab` fallback | Production-ready |
| Linux x64 | `dlsym` + ELF64 `.symtab` fallback | Production-ready |
| Windows x86 | Sig scan + `thiscall` | Experimental |
| Windows x64 | Sig scan + C ABI | Experimental |
