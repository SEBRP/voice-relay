# daemon

Async UDP relay daemon for voice relay. Receives voice packets from any number of Garry's Mod servers and forwards them to all other connected servers.

## Usage

```bash
./daemon                         # uses config.toml in current directory
./daemon --config /path/to.toml  # custom config path
```

## Docker

```bash
docker compose up -d
docker attach voice-daemon

# Or manually:
docker build -f Dockerfile -t daemon ..
docker run -d -p 4000:4000/udp \
  -v ./config.toml:/app/config.toml:ro \
  -v voice-relay-logs:/var/voice-relay/logs \
  daemon
```

## How it works

1. Binds UDP on `0.0.0.0:<port>` (tokio async)
2. Auto-registers servers on first valid packet — zero configuration
3. Voice from server A is forwarded verbatim to B, C, D, …
4. Sends `DaemonHeartbeat` to all peers every 60 seconds
5. Stale servers removed after 90 seconds of silence
6. `Disconnect` packets trigger immediate deregistration
7. `Ctrl+C` notifies all peers before exit

## Building

```bash
cargo build --release
```

See the [root README](../README.md) for full project documentation.
