use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Instant;

use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::time::{self, Duration};

use protocol::{self as protocol, HeaderError, PacketType, HEADER_SIZE, MAX_PACKET_SIZE, STEAMID_SIZE, CHANNEL_SIZE};

const STALE_TIMEOUT: Duration = Duration::from_secs(90);
const CLEANUP_INTERVAL: Duration = Duration::from_secs(10);
const DAEMON_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Info = 1,
    Heartbeat = 2,
    Verbose = 3,
}

impl LogLevel {
    pub fn label(self) -> &'static str {
        match self {
            LogLevel::Info => "Info",
            LogLevel::Heartbeat => "Heartbeat",
            LogLevel::Verbose => "Verbose",
        }
    }
}

#[derive(Clone)]
pub struct PeerInfo {
    pub addr: SocketAddr,
    pub last_seen: Instant,
    pub packets_relayed: u64,
}

pub enum ServerEvent {
    Log(LogLevel, String),
    PeerUpdate(Vec<PeerInfo>),
}

pub struct RelayServer {
    socket: UdpSocket,
    peers: HashMap<SocketAddr, PeerInfo>,
    tx: mpsc::UnboundedSender<ServerEvent>,
}

impl RelayServer {
    pub async fn new(bind: std::net::IpAddr, port: u16, tx: mpsc::UnboundedSender<ServerEvent>) -> std::io::Result<Self> {
        let addr = std::net::SocketAddr::new(bind, port);
        let socket = UdpSocket::bind(addr).await?;
        tx.send(ServerEvent::Log(LogLevel::Info, format!("Listening on {}", addr))).ok();
        Ok(Self {
            socket,
            peers: HashMap::new(),
            tx,
        })
    }

    pub async fn run(mut self, mut shutdown: tokio::sync::watch::Receiver<bool>) {
        let mut buf = [0u8; MAX_PACKET_SIZE];
        let mut cleanup_interval = time::interval(CLEANUP_INTERVAL);
        let mut heartbeat_interval = time::interval(DAEMON_HEARTBEAT_INTERVAL);

        loop {
            tokio::select! {
                result = self.socket.recv_from(&mut buf) => {
                    match result {
                        Ok((len, src)) => self.handle_packet(&buf[..len], src).await,
                        Err(e) => self.log(LogLevel::Info, format!("recv_from error: {}", e)),
                    }
                }
                _ = cleanup_interval.tick() => {
                    self.cleanup_stale_peers();
                }
                _ = heartbeat_interval.tick() => {
                    self.send_daemon_heartbeat().await;
                }
                _ = shutdown.changed() => {
                    self.log(LogLevel::Info, "Shutdown signal received, notifying peers...".to_string());
                    self.notify_peers_shutdown().await;
                    self.log(LogLevel::Info, "Daemon stopped".to_string());
                    return;
                }
            }
        }
    }

    async fn handle_packet(&mut self, data: &[u8], src: SocketAddr) {
        let ptype = match protocol::validate_header(data) {
            Ok(t) => t,
            Err(HeaderError::VersionMismatch { remote }) => {
                self.log(LogLevel::Info, format!(
                    "Protocol version mismatch from {} — remote v{}, expected v{}",
                    src, remote, protocol::VERSION,
                ));
                return;
            }
            Err(e) => {
                self.log(LogLevel::Info, format!(
                    "Invalid packet from {} ({} bytes) — {:?}",
                    src,
                    data.len(),
                    e,
                ));
                return;
            }
        };

        match ptype {
            PacketType::Voice => {
                if data.len() < HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE {
                    self.log(LogLevel::Info, format!(
                        "Voice packet from {} too short ({} bytes)",
                        src,
                        data.len(),
                    ));
                    return;
                }

                let steamid = u64::from_le_bytes(
                    data[HEADER_SIZE..HEADER_SIZE + STEAMID_SIZE]
                        .try_into()
                        .unwrap(),
                );
                let channel = u16::from_le_bytes(
                    data[HEADER_SIZE + STEAMID_SIZE..HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE]
                        .try_into()
                        .unwrap(),
                );
                self.log(LogLevel::Verbose, format!(
                    "Voice from {} (SteamID: {}, channel: {}) — {} bytes payload",
                    src,
                    steamid,
                    channel,
                    data.len() - HEADER_SIZE,
                ));

                self.touch_peer(src, true);
                self.relay_to_others(data, src).await;
            }
            PacketType::Heartbeat => {
                self.touch_peer(src, false);
                metrics::counter!("voice_heartbeats_total").increment(1);
                self.log(LogLevel::Heartbeat, format!("Heartbeat from {}", src));
            }
            PacketType::Disconnect => {
                self.log(LogLevel::Info, format!("Server {} disconnected", src));
                self.peers.remove(&src);
                metrics::counter!("voice_disconnects_total").increment(1);
                metrics::gauge!("voice_peers_connected").set(self.peers.len() as f64);
                self.emit_peer_update();
            }
            PacketType::DaemonHeartbeat => {
                // Game servers should not send DaemonHeartbeat; ignore.
            }
        }
    }

    fn touch_peer(&mut self, addr: SocketAddr, count_packet: bool) {
        let is_new = match self.peers.entry(addr) {
            Entry::Occupied(mut e) => {
                let p = e.get_mut();
                p.last_seen = Instant::now();
                if count_packet {
                    p.packets_relayed += 1;
                }
                false
            }
            Entry::Vacant(e) => {
                e.insert(PeerInfo {
                    addr,
                    last_seen: Instant::now(),
                    packets_relayed: u64::from(count_packet),
                });
                true
            }
        };

        if is_new {
            self.log(LogLevel::Info, format!(
                "New server registered: {} (total: {})",
                addr,
                self.peers.len(),
            ));
            metrics::gauge!("voice_peers_connected").set(self.peers.len() as f64);
        }
        self.emit_peer_update();
    }

    async fn relay_to_others(&self, data: &[u8], sender: SocketAddr) {
        let peer_count = self.peers.len().saturating_sub(1);
        if peer_count == 0 {
            self.log(LogLevel::Verbose, "No other peers to relay to".to_string());
            return;
        }

        metrics::counter!("voice_packets_relayed_total").increment(peer_count as u64);
        metrics::counter!("voice_bytes_relayed_total").increment((data.len() * peer_count) as u64);

        self.log(LogLevel::Verbose, format!(
            "Relaying {} bytes to {} peer(s)",
            data.len(),
            peer_count,
        ));

        for peer in self.peers.keys() {
            if *peer == sender {
                continue;
            }
            if let Err(e) = self.socket.send_to(data, peer).await {
                self.log(LogLevel::Info, format!("Failed to relay to {}: {}", peer, e));
                metrics::counter!("voice_relay_errors_total").increment(1);
            }
        }
    }

    fn cleanup_stale_peers(&mut self) {
        let before = self.peers.len();
        self.peers.retain(|addr, info| {
            let elapsed = info.last_seen.elapsed();
            if elapsed < STALE_TIMEOUT {
                true
            } else {
                self.tx
                    .send(ServerEvent::Log(LogLevel::Info, format!(
                        "Server {} timed out ({}s since last packet)",
                        addr,
                        elapsed.as_secs(),
                    )))
                    .ok();
                false
            }
        });
        let reaped = before - self.peers.len();
        if reaped > 0 {
            metrics::counter!("voice_peers_reaped_total").increment(reaped as u64);
            metrics::gauge!("voice_peers_connected").set(self.peers.len() as f64);
            self.emit_peer_update();
        }
    }

    fn emit_peer_update(&self) {
        let peers: Vec<PeerInfo> = self.peers.values().cloned().collect();
        self.tx.send(ServerEvent::PeerUpdate(peers)).ok();
    }

    fn log(&self, level: LogLevel, msg: String) {
        self.tx.send(ServerEvent::Log(level, msg)).ok();
    }

    async fn notify_peers_shutdown(&self) {
        let header = protocol::build_header(protocol::PacketType::Disconnect);
        for peer in self.peers.keys() {
            let _ = self.socket.send_to(&header, peer).await;
        }
    }

    async fn send_daemon_heartbeat(&self) {
        if self.peers.is_empty() {
            return;
        }
        let header = protocol::build_header(PacketType::DaemonHeartbeat);
        for peer in self.peers.keys() {
            if let Err(e) = self.socket.send_to(&header, peer).await {
                self.log(LogLevel::Heartbeat, format!("Daemon heartbeat send to {} failed: {}", peer, e));
            }
        }
        self.log(LogLevel::Heartbeat, format!(
            "Sent daemon heartbeat to {} peer(s)",
            self.peers.len(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddr};
    use tokio::sync::mpsc;

    /// Create a test relay server bound to localhost on an OS-assigned port.
    async fn test_server() -> (RelayServer, mpsc::UnboundedReceiver<ServerEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let server = RelayServer::new(Ipv4Addr::LOCALHOST.into(), 0, tx)
            .await
            .expect("Failed to bind test socket");
        (server, rx)
    }

    fn dummy_addr(port: u16) -> SocketAddr {
        SocketAddr::new(Ipv4Addr::new(10, 0, 0, 1).into(), port)
    }

    // -- LogLevel -----------------------------------------------------------

    #[test]
    fn log_level_label() {
        assert_eq!(LogLevel::Info.label(), "Info");
        assert_eq!(LogLevel::Heartbeat.label(), "Heartbeat");
        assert_eq!(LogLevel::Verbose.label(), "Verbose");
    }

    #[test]
    fn log_level_ordering() {
        assert!(LogLevel::Info < LogLevel::Heartbeat);
        assert!(LogLevel::Heartbeat < LogLevel::Verbose);
    }

    // -- touch_peer ---------------------------------------------------------

    #[tokio::test]
    async fn touch_peer_registers_new_peer() {
        let (mut server, _rx) = test_server().await;
        let addr = dummy_addr(5000);

        assert!(server.peers.is_empty());
        server.touch_peer(addr, false);

        assert_eq!(server.peers.len(), 1);
        let peer = server.peers.get(&addr).unwrap();
        assert_eq!(peer.addr, addr);
        assert_eq!(peer.packets_relayed, 0);
    }

    #[tokio::test]
    async fn touch_peer_counts_packets() {
        let (mut server, _rx) = test_server().await;
        let addr = dummy_addr(5000);

        server.touch_peer(addr, true);
        assert_eq!(server.peers[&addr].packets_relayed, 1);

        server.touch_peer(addr, true);
        assert_eq!(server.peers[&addr].packets_relayed, 2);

        server.touch_peer(addr, false); // heartbeat — no count
        assert_eq!(server.peers[&addr].packets_relayed, 2);
    }

    #[tokio::test]
    async fn touch_peer_updates_last_seen() {
        let (mut server, _rx) = test_server().await;
        let addr = dummy_addr(5000);

        server.touch_peer(addr, false);
        let first_seen = server.peers[&addr].last_seen;

        // Tiny sleep so Instant::now() advances
        tokio::time::sleep(Duration::from_millis(5)).await;
        server.touch_peer(addr, false);
        let second_seen = server.peers[&addr].last_seen;

        assert!(second_seen > first_seen);
    }

    // -- cleanup_stale_peers ------------------------------------------------

    #[tokio::test]
    async fn cleanup_removes_stale_peers() {
        let (mut server, _rx) = test_server().await;
        let fresh = dummy_addr(5000);
        let stale = dummy_addr(5001);

        server.touch_peer(fresh, false);
        // Manually insert a stale peer with old last_seen
        server.peers.insert(stale, PeerInfo {
            addr: stale,
            last_seen: Instant::now() - STALE_TIMEOUT - Duration::from_secs(1),
            packets_relayed: 0,
        });

        assert_eq!(server.peers.len(), 2);
        server.cleanup_stale_peers();
        assert_eq!(server.peers.len(), 1);
        assert!(server.peers.contains_key(&fresh));
        assert!(!server.peers.contains_key(&stale));
    }

    #[tokio::test]
    async fn cleanup_keeps_fresh_peers() {
        let (mut server, _rx) = test_server().await;
        let a = dummy_addr(5000);
        let b = dummy_addr(5001);

        server.touch_peer(a, false);
        server.touch_peer(b, false);

        server.cleanup_stale_peers();
        assert_eq!(server.peers.len(), 2);
    }

    // -- handle_packet (integration) ----------------------------------------

    #[tokio::test]
    async fn handle_heartbeat_registers_peer() {
        let (mut server, _rx) = test_server().await;
        let src = dummy_addr(6000);
        let pkt = protocol::build_header(PacketType::Heartbeat);

        server.handle_packet(&pkt, src).await;

        assert_eq!(server.peers.len(), 1);
        assert!(server.peers.contains_key(&src));
        assert_eq!(server.peers[&src].packets_relayed, 0);
    }

    #[tokio::test]
    async fn handle_voice_requires_steamid() {
        let (mut server, _rx) = test_server().await;
        let src = dummy_addr(6000);

        // Voice with only header (no steamid) — should be rejected
        let pkt = protocol::build_header(PacketType::Voice);
        server.handle_packet(&pkt, src).await;
        assert!(server.peers.is_empty(), "short voice packet should not register peer");

        // Voice with header + 8-byte steamid + 2-byte channel — should be accepted
        let mut full_pkt = Vec::from(pkt);
        full_pkt.extend_from_slice(&42u64.to_le_bytes()); // steamid
        full_pkt.extend_from_slice(&0u16.to_le_bytes());  // channel
        full_pkt.extend_from_slice(&[0u8; 20]); // some audio data
        server.handle_packet(&full_pkt, src).await;
        assert_eq!(server.peers.len(), 1);
        assert_eq!(server.peers[&src].packets_relayed, 1);
    }

    #[tokio::test]
    async fn handle_disconnect_removes_peer() {
        let (mut server, _rx) = test_server().await;
        let src = dummy_addr(6000);

        // Register via heartbeat first
        server.handle_packet(&protocol::build_header(PacketType::Heartbeat), src).await;
        assert_eq!(server.peers.len(), 1);

        // Disconnect should remove the peer
        server.handle_packet(&protocol::build_header(PacketType::Disconnect), src).await;
        assert!(server.peers.is_empty());
    }

    #[tokio::test]
    async fn handle_invalid_header_ignored() {
        let (mut server, _rx) = test_server().await;
        let src = dummy_addr(6000);

        // Too short
        server.handle_packet(&[0x47], src).await;
        assert!(server.peers.is_empty());

        // Bad magic
        server.handle_packet(&[0, 0, 0, 0, 1, 1], src).await;
        assert!(server.peers.is_empty());
    }

    #[tokio::test]
    async fn handle_daemon_heartbeat_ignored() {
        let (mut server, _rx) = test_server().await;
        let src = dummy_addr(6000);

        server.handle_packet(&protocol::build_header(PacketType::DaemonHeartbeat), src).await;
        // DaemonHeartbeat from a client should be silently ignored — no peer registered
        assert!(server.peers.is_empty());
    }

    // -- relay integration --------------------------------------------------

    #[tokio::test]
    async fn voice_relayed_to_other_peers() {
        let (mut server, _rx) = test_server().await;
        let server_addr = server.socket.local_addr().unwrap();

        // Bind two "game server" sockets
        let gs1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let gs2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let gs1_addr = gs1.local_addr().unwrap();
        let gs2_addr = gs2.local_addr().unwrap();

        // Register both peers via heartbeat
        server.handle_packet(&protocol::build_header(PacketType::Heartbeat), gs1_addr).await;
        server.handle_packet(&protocol::build_header(PacketType::Heartbeat), gs2_addr).await;
        assert_eq!(server.peers.len(), 2);

        // Build a voice packet from gs1
        let mut voice = Vec::from(protocol::build_header(PacketType::Voice));
        voice.extend_from_slice(&123u64.to_le_bytes()); // steamid
        voice.extend_from_slice(&0u16.to_le_bytes());   // channel
        voice.extend_from_slice(b"audio_data_here");

        // Relay from gs1 — gs2 should receive it
        server.handle_packet(&voice, gs1_addr).await;

        // gs2 should receive the relayed voice packet
        let mut recv_buf = [0u8; MAX_PACKET_SIZE];
        gs2.connect(server_addr).await.unwrap(); // needed for recv
        let len = tokio::time::timeout(Duration::from_millis(100), gs2.recv(&mut recv_buf))
            .await
            .expect("timeout waiting for relay")
            .expect("recv failed");
        assert_eq!(&recv_buf[..len], &voice);
    }
}
