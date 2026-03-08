//! Wire protocol: `[4B "SEBV"] [1B version] [1B type] [payload]`
//! Voice payload: `[8B SteamID64 LE] [2B channel LE] [raw voice data]`

pub const MAGIC: [u8; 4] = *b"SEBV";
pub const VERSION: u8 = 1;

pub const HEADER_SIZE: usize = 6;
pub const STEAMID_SIZE: usize = 8;
pub const CHANNEL_SIZE: usize = 2;
pub const MAX_PACKET_SIZE: usize = 8192;

pub fn epoch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketType {
    Voice = 0x01,
    Heartbeat = 0x02,
    Disconnect = 0x03,
    DaemonHeartbeat = 0x04,
}

impl PacketType {
    pub fn from_u8(val: u8) -> Option<Self> {
        match val {
            0x01 => Some(Self::Voice),
            0x02 => Some(Self::Heartbeat),
            0x03 => Some(Self::Disconnect),
            0x04 => Some(Self::DaemonHeartbeat),
            _ => None,
        }
    }
}

impl std::fmt::Display for PacketType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Voice => write!(f, "Voice"),
            Self::Heartbeat => write!(f, "Heartbeat"),
            Self::Disconnect => write!(f, "Disconnect"),
            Self::DaemonHeartbeat => write!(f, "DaemonHeartbeat"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderError {
    TooShort,
    BadMagic,
    VersionMismatch { remote: u8 },
    UnknownType(u8),
}

pub fn validate_header(buf: &[u8]) -> Result<PacketType, HeaderError> {
    if buf.len() < HEADER_SIZE {
        return Err(HeaderError::TooShort);
    }
    if buf[0..4] != MAGIC {
        return Err(HeaderError::BadMagic);
    }
    if buf[4] != VERSION {
        return Err(HeaderError::VersionMismatch { remote: buf[4] });
    }
    PacketType::from_u8(buf[5]).ok_or(HeaderError::UnknownType(buf[5]))
}

pub fn build_header(ptype: PacketType) -> [u8; HEADER_SIZE] {
    let mut header = [0u8; HEADER_SIZE];
    header[0..4].copy_from_slice(&MAGIC);
    header[4] = VERSION;
    header[5] = ptype as u8;
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    // -- PacketType::from_u8 ------------------------------------------------

    #[test]
    fn packet_type_from_u8_valid() {
        assert_eq!(PacketType::from_u8(0x01), Some(PacketType::Voice));
        assert_eq!(PacketType::from_u8(0x02), Some(PacketType::Heartbeat));
        assert_eq!(PacketType::from_u8(0x03), Some(PacketType::Disconnect));
        assert_eq!(PacketType::from_u8(0x04), Some(PacketType::DaemonHeartbeat));
    }

    #[test]
    fn packet_type_from_u8_invalid() {
        assert_eq!(PacketType::from_u8(0x00), None);
        assert_eq!(PacketType::from_u8(0x05), None);
        assert_eq!(PacketType::from_u8(0xFF), None);
    }

    // -- PacketType::Display ------------------------------------------------

    #[test]
    fn packet_type_display() {
        assert_eq!(PacketType::Voice.to_string(), "Voice");
        assert_eq!(PacketType::Heartbeat.to_string(), "Heartbeat");
        assert_eq!(PacketType::Disconnect.to_string(), "Disconnect");
        assert_eq!(PacketType::DaemonHeartbeat.to_string(), "DaemonHeartbeat");
    }

    // -- build_header -------------------------------------------------------

    #[test]
    fn build_header_voice() {
        let h = build_header(PacketType::Voice);
        assert_eq!(&h[0..4], b"SEBV");
        assert_eq!(h[4], VERSION);
        assert_eq!(h[5], 0x01);
    }

    #[test]
    fn build_header_all_types() {
        for ptype in [PacketType::Voice, PacketType::Heartbeat, PacketType::Disconnect, PacketType::DaemonHeartbeat] {
            let h = build_header(ptype);
            assert_eq!(&h[0..4], &MAGIC);
            assert_eq!(h[4], VERSION);
            assert_eq!(h[5], ptype as u8);
        }
    }

    // -- validate_header ----------------------------------------------------

    #[test]
    fn validate_header_roundtrip() {
        for ptype in [PacketType::Voice, PacketType::Heartbeat, PacketType::Disconnect, PacketType::DaemonHeartbeat] {
            let h = build_header(ptype);
            assert_eq!(validate_header(&h), Ok(ptype));
        }
    }

    #[test]
    fn validate_header_with_payload() {
        let mut buf = Vec::from(build_header(PacketType::Voice));
        buf.extend_from_slice(&[0u8; 100]); // voice payload
        assert_eq!(validate_header(&buf), Ok(PacketType::Voice));
    }

    #[test]
    fn validate_header_too_short() {
        assert_eq!(validate_header(&[]), Err(HeaderError::TooShort));
        assert_eq!(validate_header(&[0x47, 0x4D, 0x38, 0x42, 0x01]), Err(HeaderError::TooShort));
    }

    #[test]
    fn validate_header_bad_magic() {
        let buf = [0x00, 0x00, 0x00, 0x00, VERSION, 0x01];
        assert_eq!(validate_header(&buf), Err(HeaderError::BadMagic));
    }

    #[test]
    fn validate_header_version_mismatch() {
        let mut h = build_header(PacketType::Voice);
        h[4] = VERSION + 1;
        assert_eq!(validate_header(&h), Err(HeaderError::VersionMismatch { remote: VERSION + 1 }));
    }

    #[test]
    fn validate_header_unknown_type() {
        let mut h = build_header(PacketType::Voice);
        h[5] = 0xFF;
        assert_eq!(validate_header(&h), Err(HeaderError::UnknownType(0xFF)));
    }

    // -- epoch_secs ---------------------------------------------------------

    #[test]
    fn epoch_secs_returns_reasonable_value() {
        let now = epoch_secs();
        // Should be after 2024-01-01 and before 2100-01-01
        assert!(now > 1_704_067_200, "epoch_secs too small: {now}");
        assert!(now < 4_102_444_800, "epoch_secs too large: {now}");
    }

    // -- Constants ----------------------------------------------------------

    #[test]
    fn constants_are_consistent() {
        assert_eq!(MAGIC, *b"SEBV");
        assert_eq!(HEADER_SIZE, 6);
        assert_eq!(STEAMID_SIZE, 8);
        assert_eq!(CHANNEL_SIZE, 2);
        assert!(MAX_PACKET_SIZE > HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE);
    }
}
