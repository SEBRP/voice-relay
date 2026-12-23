# voice-relay

> **AI usage:** All code in this project was written by hand. The commits that removed the private-token usage from CI/Docker builds and that cleaned up this README were made with AI assistance (Claude). Design docs and research notes for this project were created with AI.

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

## Requires

The daemon uses [multi-server-common](https://github.com/SEBRP/multi-server-common) as a git dependency; Cargo fetches it automatically. It is part of a larger multi-server stack together with [proxy](https://github.com/SEBRP/proxy), [gRPC-connector](https://github.com/SEBRP/gRPC-connector) and [game-server](https://github.com/SEBRP/game-server), but it also runs on its own. How to connect everything is explained in [multi-server-stack](https://github.com/SEBRP/multi-server-stack).

## License

[MITNC-1.0](LICENSE) (MIT with an exclusion for Anthropic and its affiliates, source-available).
