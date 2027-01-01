//! Turns sleeping servers on with Wake-on-LAN. The packet only reaches machines
//! on the sender's network, so other servers can send it too.

use crate::{
    error::{AppError, Result},
    remote, AppState, Core,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::post,
    Json, Router,
};
use kame_protocol::*;
use reqwest::Method;
use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    time::Duration,
};
use tokio::{task::JoinSet, time::timeout};

const PORT: u16 = 9;
/// For one other server to send the packet.
const TIMEOUT: Duration = Duration::from_secs(3);

pub fn routes() -> Router<AppState> {
    Router::new().route("/wol/send", post(send)).route("/nodes/{id}/wake", post(wake))
}

// ---- the packet ----

/// Reads `AA:BB:CC:DD:EE:FF` or `AA-BB-CC-DD-EE-FF`, in any case.
pub(crate) fn parse_mac(text: &str) -> Result<[u8; 6]> {
    let text = text.trim();
    let separator = if text.contains('-') { '-' } else { ':' };
    let parts: Vec<&str> = text.split(separator).collect();
    let invalid = || {
        AppError::bad_request(format!(
            "잘못된 MAC 주소입니다: '{text}'. AA:BB:CC:DD:EE:FF 형식으로 입력하세요."
        ))
    };
    let mut mac = [0; 6];
    if parts.len() != mac.len() {
        return Err(invalid());
    }
    for (byte, part) in mac.iter_mut().zip(parts) {
        // `from_str_radix` alone would take "+A".
        if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        *byte = u8::from_str_radix(part, 16).map_err(|_| invalid())?;
    }
    Ok(mac)
}

/// The form in which MAC addresses are saved: uppercase with colons.
pub(crate) fn normalize_mac(text: &str) -> Result<String> {
    Ok(parse_mac(text)?.map(|byte| format!("{byte:02X}")).join(":"))
}

pub(crate) fn build_magic_packet(mac: &[u8; 6]) -> [u8; 102] {
    let mut packet = [0xFF; 102];
    for (byte, value) in packet[6..].iter_mut().zip(mac.iter().cycle()) {
        *byte = *value;
    }
    packet
}

/// Where to send the packet: an IPv4 address with an optional port.
pub(crate) fn parse_broadcast(text: Option<&str>) -> Result<SocketAddrV4> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(SocketAddrV4::new(Ipv4Addr::BROADCAST, PORT));
    };
    text.parse()
        .or_else(|_| text.parse().map(|ip: Ipv4Addr| SocketAddrV4::new(ip, PORT)))
        .map_err(|_| AppError::bad_request(format!("잘못된 브로드캐스트 주소입니다: '{text}'")))
}

pub(crate) fn send_magic_packet(mac: &str, broadcast: Option<&str>) -> Result<()> {
    let packet = build_magic_packet(&parse_mac(mac)?);
    let target = parse_broadcast(broadcast)?;
    let send = || -> io::Result<()> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        socket.set_broadcast(true)?;
        socket.send_to(&packet, target).map(drop)
    };
    send().map_err(|error| {
        let message = format!("매직 패킷을 보내지 못했습니다: {error}");
        AppError::new(StatusCode::BAD_GATEWAY, message)
    })
}

// ---- routes ----

/// Sends a packet from this machine, also on behalf of other servers.
async fn send(
    State(core): State<AppState>,
    Json(request): Json<WolSendRequest>,
) -> Result<Json<WolResult>> {
    send_magic_packet(&request.mac, request.broadcast.as_deref())?;
    Ok(Json(WolResult {
        ok: true,
        sent_from: vec![core.local_node_id.clone()],
        failed: Vec::new(),
        message: "매직 패킷을 보냈습니다.".into(),
    }))
}

async fn wake(State(core): State<AppState>, Path(id): Path<String>) -> Result<Json<WolResult>> {
    let target = core.store.node(&id).await?;
    if !target.wol_enabled {
        return Err(AppError::bad_request("이 서버는 Wake-on-LAN이 꺼져 있습니다."));
    }
    let Some(mac) = target.wol_mac else {
        return Err(AppError::bad_request("이 서버의 MAC 주소가 없습니다."));
    };
    let request = WolSendRequest { mac, broadcast: target.wol_broadcast };

    let mut senders = core.store.nodes().await?;
    match &target.wol_relay_node_id {
        Some(relay) => {
            senders.retain(|n| n.id == *relay);
            if senders.is_empty() {
                return Err(AppError::bad_request(
                    "중계 서버를 찾을 수 없습니다. WoL 설정에서 다시 선택하세요.",
                ));
            }
        }
        None => senders.retain(|n| {
            n.id == core.local_node_id
                || (n.id != id
                    && n.mode != NodeMode::Offline
                    && n.address.as_deref().is_some_and(|a| !a.is_empty()))
        }),
    }

    let mut requests = JoinSet::new();
    for sender in senders {
        let (core, request) = (core.clone(), request.clone());
        requests.spawn(async move {
            let sent = match timeout(TIMEOUT, send_from(&core, &sender.id, &request)).await {
                Ok(sent) => sent.map_err(|error| error.message),
                Err(_) => Err(format!("'{}' 서버 응답 시간 초과", sender.name)),
            };
            (sender, sent)
        });
    }
    let (mut sent, mut failed) = (Vec::new(), Vec::new());
    while let Some(done) = requests.join_next().await {
        match done {
            Ok((node, Ok(()))) => sent.push((node.id, node.name)),
            Ok((node, Err(error))) => failed.push((node.id, error)),
            Err(error) => tracing::error!(%error, "a wake request crashed"),
        }
    }
    sent.sort();
    failed.sort();
    let (sent_from, names): (Vec<_>, Vec<_>) = sent.into_iter().unzip();
    let (failed, errors): (Vec<_>, Vec<_>) = failed.into_iter().unzip();
    let ok = !sent_from.is_empty();
    let message = if ok {
        format!("매직 패킷을 보냈습니다 (발신: {})", names.join(", "))
    } else {
        format!("매직 패킷을 보내지 못했습니다: {}", errors.join(" · "))
    };
    Ok(Json(WolResult { ok, sent_from, failed, message }))
}

async fn send_from(core: &Core, node_id: &str, request: &WolSendRequest) -> Result<()> {
    let Some(remote) = remote::of(core, node_id).await? else {
        return send_magic_packet(&request.mac, request.broadcast.as_deref());
    };
    let result: WolResult = remote.execute(Method::POST, "/wol/send", request, TIMEOUT).await?;
    if result.ok { Ok(()) } else { Err(remote.failed(result.message)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: [u8; 6] = [0xAA, 0xBB, 0xCC, 0x0D, 0xEE, 0xFF];

    #[test]
    fn mac_addresses_are_normalized() {
        for text in ["AA:BB:CC:0D:EE:FF", "aa-bb-cc-0d-ee-ff", " aA:bb:CC:0d:ee:ff "] {
            assert_eq!(parse_mac(text).unwrap(), MAC, "{text}");
            assert_eq!(normalize_mac(text).unwrap(), "AA:BB:CC:0D:EE:FF");
        }
    }

    #[test]
    fn invalid_mac_addresses_are_refused() {
        for text in [
            "",
            "AABBCC0DEEFF",
            "AA:BB:CC:DD:EE",
            "AA:BB:CC:DD:EE:FF:00",
            "AA:BB:CC:DD:EE:GG",
            "AA:BB:CC:DD:EE:+F",
            "AA:BB:CC:DD:EE:F",
            "AA:BB-CC:DD-EE:FF",
        ] {
            assert_eq!(parse_mac(text).unwrap_err().status, StatusCode::BAD_REQUEST, "{text}");
        }
    }

    #[test]
    fn magic_packets_repeat_the_mac_16_times() {
        let packet = build_magic_packet(&MAC);
        assert_eq!(packet.len(), 102);
        assert_eq!(packet[..6], [0xFF; 6]);
        assert_eq!(packet[6..], MAC.repeat(16));
    }

    #[test]
    fn broadcast_addresses_have_defaults() {
        for (text, address) in [
            (None, "255.255.255.255:9"),
            (Some(" "), "255.255.255.255:9"),
            (Some("192.168.0.255"), "192.168.0.255:9"),
            (Some("192.168.0.255:7"), "192.168.0.255:7"),
        ] {
            assert_eq!(parse_broadcast(text).unwrap().to_string(), address);
        }
        assert!(parse_broadcast(Some("nas")).is_err());
        assert!(parse_broadcast(Some("1.2.3.4:x")).is_err());
    }

    #[test]
    fn packets_are_sent() {
        let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
        receiver.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let address = receiver.local_addr().unwrap().to_string();
        send_magic_packet("AA:BB:CC:0D:EE:FF", Some(&address)).unwrap();
        let mut buffer = [0; 200];
        let length = receiver.recv(&mut buffer).unwrap();
        assert_eq!(buffer[..length], build_magic_packet(&MAC));
    }
}
