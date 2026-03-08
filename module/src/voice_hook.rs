use crate::msg;
use crate::warn;
use crate::CONNECTED;
use std::sync::atomic::Ordering;

use protocol::{self as protocol, PacketType, HEADER_SIZE, STEAMID_SIZE, CHANNEL_SIZE};

use crate::{DETOUR, NET};

// -- SV_BroadcastVoiceData --------------------------------------------------

#[cfg(all(target_os = "windows", target_arch = "x86"))]
pub const BROADCAST_VOICE_SIGS: &[&str] = &[
    "55 8B EC A1 ?? ?? ?? ?? 83 EC 50 83 78 30 00 0F 84 ?? ?? ?? ?? 53 8D 4D D8 C6 45 B4 01 C7 45 ?? ?? ?? ?? ??",
    "55 8B EC 8B 0D ?? ?? ?? ?? 83 EC 58 81 F9 ?? ?? ?? ??",
    "55 8B EC A1 ?? ?? ?? ?? 83 EC 50",
];

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub const BROADCAST_VOICE_SIGS: &[&str] = &[
    "48 89 5C 24 ?? 56 57 41 56 48 81 EC ?? ?? ?? ?? 8B F2 4C 8B F1",
];

#[cfg(target_os = "linux")]
pub const BROADCAST_VOICE_SYMBOL: &[u8] = b"_Z21SV_BroadcastVoiceDataP7IClientiPcx\0";

pub type SvBroadcastVoiceDataFn = unsafe extern "C" fn(
    cl: *mut std::ffi::c_void,
    n_bytes: i32,
    data: *mut u8,
    xuid: i64,
);

// -- CBaseServer::GetClient -------------------------------------------------

// On Linux and Windows x86_64: "C" ABI (this as first parameter).
// On Windows x86: __thiscall (this in ECX register).
#[cfg(not(all(target_os = "windows", target_arch = "x86")))]
pub type GetClientFn = unsafe extern "C" fn(
    this: *mut std::ffi::c_void,
    index: i32,
) -> *mut std::ffi::c_void;

#[cfg(all(target_os = "windows", target_arch = "x86"))]
pub type GetClientFn = unsafe extern "thiscall" fn(
    this: *mut std::ffi::c_void,
    index: i32,
) -> *mut std::ffi::c_void;

#[cfg(target_os = "linux")]
pub const GET_CLIENT_SYMBOL: &[u8] = b"_ZN11CBaseServer9GetClientEi\0";

// Signature patterns for CBaseServer::GetClient on Windows.
// These may need updating when GMod updates the engine.
#[cfg(all(target_os = "windows", target_arch = "x86"))]
pub const GET_CLIENT_SIGS: &[&str] = &[
    // CBaseServer::GetClient(int) — x86, accesses m_Clients vector
    "55 8B EC 8B 45 ?? 3B 81 ?? ?? ?? ?? 7D ?? 8B 89 ?? ?? ?? ?? 8D 04 ??",
    "56 8B F1 8B 46 ?? 8B 56 ?? 2B D0 C1 FA ?? 3B 55 ?? 7E ?? 33 C0",
];

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub const GET_CLIENT_SIGS: &[&str] = &[
    // CBaseServer::GetClient(int) — x64
    "48 63 C2 48 8B 89 ?? ?? ?? ?? 48 8D 04 C1",
    "44 8B CA 48 63 C2 48 39 81 ?? ?? ?? ??",
];

// IClient struct offsets — may differ between GCC and MSVC builds.
// These are the offsets to the SteamID field within the IClient object.
#[cfg(all(target_os = "linux", target_arch = "x86"))]
pub const ICLIENT_STEAMID_OFFSET: usize = 181;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub const ICLIENT_STEAMID_OFFSET: usize = 189;

// MSVC struct layout may differ from GCC — these need verification
// on a running Windows SRCDS. Start with the same values.
#[cfg(all(target_os = "windows", target_arch = "x86"))]
pub const ICLIENT_STEAMID_OFFSET: usize = 181;

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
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
