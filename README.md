# voice-relay

Real-time cross-server voice chat for Garry's Mod. Players on one server are heard by players on another — each remote speaker gets their own in-game bot for voice playback.

## Architecture

```text
[GMod Server A]  ──UDP──▶  [daemon]  ──UDP──▶  [GMod Server B]
  (module)       ◀──UDP──           ◀──UDP──    (module)
                               ▲
                          [protocol]
                          (shared lib)
```

Each game server runs the binary module, which hooks `SV_BroadcastVoiceData` and forwards cross-server voice to the daemon. The daemon relays it to all other connected servers. The wire format lives in the shared `protocol` crate.

## Crates

| Crate | Description |
| --- | --- |
| [`protocol`](protocol/) | Shared wire format — packet types, framing, constants. See [protocol/README.md](protocol/README.md). |
| [`module`](module/) | GMod binary module (`cdylib`). Lua API, build targets, platform support: [module/README.md](module/README.md). |
| [`daemon`](daemon/) | Standalone UDP relay daemon. Docker, TUI, file logging: [daemon/README.md](daemon/README.md). |
| [`gmod-addon`](gmod-addon/) | Lua addon — PTT keybinding and voice relay integration. |
