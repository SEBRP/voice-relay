use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;

pub struct Net {
    socket: Arc<UdpSocket>,
    dest: SocketAddr,
}

impl Net {
    pub fn new(socket: Arc<UdpSocket>, dest: SocketAddr) -> Self {
        Self { socket, dest }
    }

    pub fn send(&self, buffer: &[u8]) -> std::io::Result<usize> {
        self.socket.send_to(buffer, self.dest)
    }
}
