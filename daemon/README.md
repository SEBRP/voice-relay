# daemon

Async UDP relay daemon for voice relay. Receives voice packets from any number of Garry's Mod servers and forwards them to all other connected servers. Zero configuration — servers register on first valid packet.

## Usage

```bash
./daemon                        # config.toml in current directory
./daemon --config /path/to.toml
```

## config.toml

the default config can be inspected here [Config File](config.toml)

## Docker

```bash
docker build -f Dockerfile -t voice-daemon ..
docker run -d -p 4000:4000/udp \
  -v ./config.toml:/app/config.toml:ro \
  -v voice-relay-logs:/var/voice-relay/logs \
  voice-daemon

docker attach voice-daemon  # view TUI — Ctrl+P, Ctrl+Q to detach
```

## Terminal UI

Launches automatically when a TTY is detected, headless otherwise.

- **Connections table** — address, time since last packet (color-coded), packets relayed
- **Log panel** — timestamped, color-coded scrolling log
- Press `1`/`2`/`3` or `Tab` to cycle log level: **Info** → **Heartbeat** → **Verbose**
- `q`/`Esc` to quit

## File logging

All events written to `/var/voice-relay/logs/YYYY/MM/DD.log`.

## Building

```bash
cargo build --release
```
