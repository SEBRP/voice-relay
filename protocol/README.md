# protocol

Shared wire protocol crate for voice-relay. Single source of truth for packet framing between the Gmod module (`voice-relay`) and the relay daemon (`daemon`).

Zero runtime dependencies.

## Wire format

```
[4B magic "GM8B"] [1B version] [1B type] [payload...]
```

Voice payload: `[8B SteamID64 LE] [raw voice data]`

## Packet types

| Type | Value | Direction | Description |
|---|---|---|---|
| `Voice` | 0x01 | Module → Daemon → Modules | Voice data with SteamID |
| `Heartbeat` | 0x02 | Module → Daemon | Keep-alive from game server |
| `Disconnect` | 0x03 | Both | Graceful deregistration |
| `DaemonHeartbeat` | 0x04 | Daemon → Module | Daemon liveness signal |

## Exports

- **Constants:** `MAGIC`, `VERSION`, `HEADER_SIZE`, `STEAMID_SIZE`, `MAX_PACKET_SIZE`
- **Types:** `PacketType`, `HeaderError`
- **Functions:** `validate_header()`, `build_header()`, `epoch_secs()`

`validate_header()` returns `Result<PacketType, HeaderError>` with `HeaderError::VersionMismatch { remote }` for protocol version detection.

See the [root README](../README.md) for full project documentation.
