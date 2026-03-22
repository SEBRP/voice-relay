use crate::CONNECTED;
use std::sync::atomic::Ordering;

use protocol::{self as protocol, PacketType, HEADER_SIZE, STEAMID_SIZE, CHANNEL_SIZE};

use crate::{DETOUR, NET};

// -- SV_BroadcastVoiceData --------------------------------------------------

pub const BROADCAST_VOICE_SYMBOL: &[u8] = b"_Z21SV_BroadcastVoiceDataP7IClientiPcx\0";

pub type SvBroadcastVoiceDataFn = unsafe extern "C" fn(
    cl: *mut std::ffi::c_void,
    n_bytes: i32,
    data: *mut u8,
    xuid: i64,
);

// -- CBaseServer::GetClient -------------------------------------------------

pub type GetClientFn = unsafe extern "C" fn(
    this: *mut std::ffi::c_void,
    index: i32,
) -> *mut std::ffi::c_void;

pub const GET_CLIENT_SYMBOL: &[u8] = b"_ZN11CBaseServer9GetClientEi\0";

// IClient struct offsets — the offset to the SteamID field within the IClient object.
#[cfg(target_arch = "x86")]
pub const ICLIENT_STEAMID_OFFSET: usize = 181;

#[cfg(target_arch = "x86_64")]
pub const ICLIENT_STEAMID_OFFSET: usize = 189;

// -- Hook + relay -----------------------------------------------------------

pub unsafe extern "C" fn hooked_broadcast_voice_data(
    cl: *mut std::ffi::c_void,
    n_bytes: i32,
    data: *mut u8,
    xuid: i64,
) {
    relay_voice_packet(cl, n_bytes, data);

    let detour_guard = DETOUR.lock().unwrap();
    if let Some(ref detour) = *detour_guard {
        detour.call(cl, n_bytes, data, xuid);
    }
}

unsafe fn relay_voice_packet(cl: *mut std::ffi::c_void, n_bytes: i32, data: *mut u8) {
    if !CONNECTED.load(Ordering::Relaxed) {
        return;
    }

    if n_bytes <= 0 || (n_bytes as usize) <= STEAMID_SIZE {
        return;
    }

    let server_steamid: u64 = std::ptr::read_unaligned(
        (cl as *const u8).add(ICLIENT_STEAMID_OFFSET) as *const u64,
    );

    msg!(
        "Relay: hook fired — IClient={:?}, offset={}, read SteamID={}, n_bytes={}, xuid from data={:?}",
        cl,
        ICLIENT_STEAMID_OFFSET,
        server_steamid,
        n_bytes,
        if !data.is_null() && (n_bytes as usize) >= STEAMID_SIZE {
            Some(u64::from_le_bytes(
                std::slice::from_raw_parts(data, STEAMID_SIZE).try_into().unwrap()
            ))
        } else {
            None
        },
    );

    // Only relay if cross-server voice is active for this speaker
    let channel = {
        let speakers = crate::CROSS_SERVER_SPEAKERS.lock().unwrap();
        match speakers.get(&server_steamid) {
            Some(&ch) => ch,
            None => {
                msg!(
                    "Relay: SteamID {} not in CROSS_SERVER_SPEAKERS (count={}), skipping",
                    server_steamid,
                    speakers.len(),
                );
                return;
            }
        }
    };

    let net_guard = NET.lock().unwrap();
    let net = match net_guard.as_ref() {
        Some(n) => n,
        None => return,
    };

    let payload_len = n_bytes as usize;
    let header = protocol::build_header(PacketType::Voice);
    let mut relay_buf = vec![0u8; HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE + payload_len.saturating_sub(STEAMID_SIZE)];

    relay_buf[..HEADER_SIZE].copy_from_slice(&header);
    relay_buf[HEADER_SIZE..HEADER_SIZE + STEAMID_SIZE]
        .copy_from_slice(&server_steamid.to_le_bytes());
    relay_buf[HEADER_SIZE + STEAMID_SIZE..HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE]
        .copy_from_slice(&channel.to_le_bytes());

    if payload_len > STEAMID_SIZE {
        let voice_payload = unsafe {
            std::slice::from_raw_parts(
                data.add(STEAMID_SIZE),
                payload_len - STEAMID_SIZE,
            )
        };
        relay_buf[HEADER_SIZE + STEAMID_SIZE + CHANNEL_SIZE..].copy_from_slice(voice_payload);
        msg!("Relay: sending {} voice bytes from {} (channel {})", voice_payload.len(), server_steamid, channel);
    }

    match net.send(&relay_buf) {
        Ok(_) => {},
        Err(e) => warn!("Relay: send error: {}", e),
    }
}
