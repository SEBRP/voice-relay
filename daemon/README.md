# daemon

Async UDP relay daemon for voice rekay. Receives voice packets from any number of Garry's Mod servers and forwards them to all other connected servers.

## Usage

```bash
./daemon                         # uses config.toml in current directory
./daemon --config /path/to.toml  # custom config path
```

## Docker

```bash
docker compose up -d
docker attach voice-daemon     # view TUI
# Ctrl+P, Ctrl+Q to detach

# Or manually:
docker build -f Dockerfile -t daemon ..
docker run -d -p 4000:4000/udp \
  -v ./config.toml:/app/config.toml:ro \
  -v ./logs:/var/log/voice-daemon \
  daemon
```

Pre-built image tarballs are attached to GitHub releases:

```bash
docker load < daemon-docker.tar.gz
```

## Terminal UI

- **Connections table** — address, time since last packet (color-coded), packets relayed
- **Log panel** — timestamped, color-coded scrolling log
- **Status bar** — log level buttons, keybind hints
- Press `1`/`2`/`3` or `Tab` to cycle: **Info** → **Heartbeat** → **Verbose**
- `q`/`Esc` to quit, `Ctrl+P,Q` to detach in Docker

## File logging

All events written to `YYYY/MM/DD.log` with `[HH:MM:SS] [LEVEL]` timestamps.

- Default directory: `/var/log/voice-daemon`
- Configure via `logging.log_dir` in `config.toml`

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
