use std::collections::VecDeque;
use std::net::UdpSocket;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::thread;

use protocol::{self as protocol, HeaderError, PacketType, HEADER_SIZE, MAX_PACKET_SIZE, STEAMID_SIZE, CHANNEL_SIZE};

use crate::{msg, warn, CONNECTED, LAST_DAEMON_HEARTBEAT};
const MAX_QUEUE_SIZE: usize = 2000;

pub struct VoicePacket {
    pub speaker_steamid: u64,
    pub channel: u16,
    pub voice_data: Vec<u8>,
}

pub struct Receiver {
    running: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Receiver {
    pub fn start(
        socket: Arc<UdpSocket>,
        queue: Arc<Mutex<VecDeque<VoicePacket>>>,
    ) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let running_clone = running.clone();

        let local_addr = socket.local_addr().ok();

        let handle = thread::spawn(move || {
            let mut buf = [0u8; MAX_PACKET_SIZE];
            msg!("Receiver thread started (bound to {:?})", local_addr);

            while running_clone.load(Ordering::Relaxed) {
                let (len, src) = match socket.recv_from(&mut buf) {
                    Ok(result) => result,
                    Err(ref e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        continue;
                    }
                    Err(e) => {
                        warn!("Receiver: recv_from error: {}", e);
                        continue;
                    }
                };

                msg!("Receiver: got {} bytes from {}", len, src);

                let data = &buf[..len];
                let ptype = match protocol::validate_header(data) {
                    Ok(t) => Some(t),
                    Err(HeaderError::VersionMismatch { remote }) => {
                        warn!(
                            "Receiver: protocol version mismatch from {} — remote v{}, expected v{}",
                            src, remote, protocol::VERSION,
                        );
                        continue;
                    }
                    Err(_) => None,
                };

                if ptype == Some(PacketType::DaemonHeartbeat) {
                    LAST_DAEMON_HEARTBEAT.store(protocol::epoch_secs(), std::sync::atomic::Ordering::Relaxed);
                    msg!("Receiver: daemon heartbeat from {}", src);
                    continue;
                }

                if ptype == Some(PacketType::Disconnect) {
                    warn!("Receiver: daemon sent Disconnect — marking as disconnected");
                    CONNECTED.store(false, std::sync::atomic::Ordering::Relaxed);
                    continue;
                }

                if ptype != Some(PacketType::Voice) {
                    msg!(
                        "Receiver: dropping non-voice packet (type: {:?}, {} bytes from {})",
                        ptype, len, src,
                    );
                    continue;
                }

                if data.len() < HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE {
                    warn!(
                        "Receiver: voice packet too short ({} bytes, need at least {})",
                        data.len(),
                        HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE,
                    );
                    continue;
                }

                let speaker_steamid = u64::from_le_bytes(
                    data[HEADER_SIZE..HEADER_SIZE + STEAMID_SIZE]
                        .try_into()
                        .unwrap(),
                );
                let channel = u16::from_le_bytes(
                    data[HEADER_SIZE + STEAMID_SIZE..HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE]
                        .try_into()
                        .unwrap(),
                );
                let voice_data = data[HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE..].to_vec();

                msg!(
                    "Receiver: voice from SteamID {} channel {} — {} bytes voice data",
                    speaker_steamid,
                    channel,
                    voice_data.len(),
                );

                if let Ok(mut q) = queue.lock() {
                    if q.len() < MAX_QUEUE_SIZE {
                        msg!(
                            "Receiver: enqueued (queue size: {})",
                            q.len() + 1,
                        );
                        q.push_back(VoicePacket {
                            speaker_steamid,
                            channel,
                            voice_data,
                        });
                        crate::bots::STAT_PACKETS_RECEIVED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    } else {
                        warn!(
                            "Receiver: queue full ({}/{}), dropping packet from {}",
                            q.len(), MAX_QUEUE_SIZE, speaker_steamid,
                        );
                        crate::bots::STAT_PACKETS_DROPPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                } else {
                    warn!("Receiver: failed to lock voice queue (poisoned)");
                }
            }

            msg!("Receiver thread exiting");
        });

        Self {
            running,
            handle: Some(handle),
        }
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop();
    }
}
