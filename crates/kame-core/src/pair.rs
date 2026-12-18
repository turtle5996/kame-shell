//! Pairing codes: everything another server needs to connect, in one string.

use crate::{
    error::{AppError, Result},
    ping, AppState, Core,
};
use kame_protocol::{ClientEvent, Node, Os, PairingInfo};
use reqwest::Url;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// The contents of a `kame://pair?...` code.
pub(crate) struct Pairing {
    pub host: String,
    pub name: String,
    pub os: Os,
    pub token: String,
}

impl Pairing {
    fn parse(code: &str) -> Result<Self> {
        let invalid = |what: &str| AppError::bad_request(format!("invalid pairing code: {what}"));
        let url = Url::parse(code.trim())
            .ok()
            .filter(|url| url.scheme() == "kame" && url.host_str() == Some("pair"))
            .ok_or_else(|| invalid("it must look like kame://pair?host=...&token=..."))?;
        let field = |name: &str| {
            let value = url.query_pairs().find(|(key, _)| key == name);
            let value = value.map(|(_, value)| value.trim().to_owned()).filter(|v| !v.is_empty());
            value.ok_or_else(|| invalid(&format!("`{name}` is missing")))
        };
        let pairing = Self {
            host: field("host")?,
            name: field("name")?,
            os: field("os")?.parse().map_err(|_| invalid("unknown `os`"))?,
            token: field("token")?,
        };
        ping::base_url(&pairing.host).map_err(|e| invalid(&e))?;
        Ok(pairing)
    }

    fn code(&self) -> String {
        format!(
            "kame://pair?host={}&name={}&os={}&token={}",
            encode(&self.host),
            encode(&self.name),
            self.os,
            encode(&self.token)
        )
    }
}

/// Percent-encodes a query value, leaving the `:` of `host:port` readable.
fn encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~:".contains(&byte) {
            encoded.push(byte.into());
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// The code with which other servers connect to this one.
pub(crate) async fn info(core: &Core) -> Result<PairingInfo> {
    let node = core.store.node(&core.local_node_id).await?;
    let bound = core.address();
    let host = own_address(bound).to_string();
    let pairing = Pairing { host, name: node.name, os: node.os, token: core.token.clone() };
    Ok(PairingInfo {
        pairing_code: pairing.code(),
        host: pairing.host,
        name: pairing.name,
        os: pairing.os,
        loopback_only: bound.ip().is_loopback(),
    })
}

/// Registers the server behind a code, or updates it when it is known already,
/// then connects to it. The node stays offline if it cannot be reached.
pub(crate) async fn pair(core: &AppState, code: &str) -> Result<Node> {
    let pairing = Pairing::parse(code)?;
    let bound = core.address();
    let host = ping::base_url(&pairing.host).map_err(AppError::bad_request)?;
    for own in [bound, own_address(bound)] {
        if ping::base_url(&own.to_string()).is_ok_and(|own| own == host) {
            return Err(AppError::bad_request("a server cannot be paired with itself"));
        }
    }
    let node = {
        let _registering = core.registering.lock().await;
        core.store.pair_node(&pairing, &core.local_node_id).await?
    };
    core.emit(ClientEvent::NodeStatus(node.clone()));
    ping::ping(core, &node.id).await?;
    core.store.node(&node.id).await
}

/// The address others should use, as far as it can be told without knowing them.
pub(crate) fn own_address(bound: SocketAddr) -> SocketAddr {
    advertised(bound, detect_ip)
}

/// The address others should use: the one listened on when it is specific, else
/// the detected address of this machine.
fn advertised(bound: SocketAddr, detect: impl Fn() -> Option<IpAddr>) -> SocketAddr {
    let ip = bound.ip();
    if !ip.is_loopback() && !ip.is_unspecified() {
        return bound;
    }
    let fallback = || if ip.is_loopback() { ip } else { Ipv4Addr::LOCALHOST.into() };
    SocketAddr::new(detect().unwrap_or_else(fallback), bound.port())
}

/// This machine's Tailscale address, else the one it uses on the local network.
fn detect_ip() -> Option<IpAddr> {
    // Connecting a UDP socket sends nothing; it only picks the route.
    let source = |target: &str| {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect(target).ok()?;
        match socket.local_addr().ok()?.ip() {
            IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Some(ip),
            _ => None,
        }
    };
    // Tailscale's own resolver, which is routed through Tailscale when it is up.
    let tailscale = source("100.100.100.100:53").filter(is_tailscale);
    tailscale.or_else(|| source("8.8.8.8:53")).map(IpAddr::V4)
}

/// Tailscale uses 100.64.0.0/10.
fn is_tailscale(ip: &Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_survive_a_round_trip() {
        let pairing = Pairing {
            host: "100.64.0.10:7878".into(),
            name: "거북's Mac & co + 1".into(),
            os: Os::Macos,
            token: "a+b/c=&d".into(),
        };
        let code = pairing.code();
        assert!(code.starts_with("kame://pair?host=100.64.0.10:7878&name=%"), "{code}");
        let parsed = Pairing::parse(&format!(" {code}\n")).unwrap();
        assert_eq!((parsed.host, parsed.name), (pairing.host, pairing.name));
        assert_eq!((parsed.os, parsed.token), (pairing.os, pairing.token));
    }

    #[test]
    fn malformed_codes_are_refused() {
        for bad in [
            "",
            "hello",
            "http://pair?host=h&name=n&os=linux&token=t",
            "kame://other?host=h&name=n&os=linux&token=t",
            "kame://pair",
            "kame://pair?name=n&os=linux&token=t",
            "kame://pair?host=h&name=n&os=linux",
            "kame://pair?host=h&name=n&os=linux&token=",
            "kame://pair?host=h&name=n&os=beos&token=t",
            "kame://pair?host=ssh://h&name=n&os=linux&token=t",
        ] {
            let error = Pairing::parse(bad).err().unwrap_or_else(|| panic!("accepted {bad}"));
            assert_eq!(error.status, axum::http::StatusCode::BAD_REQUEST);
        }
    }

    #[test]
    fn a_specific_address_wins_over_detection() {
        let detected = || Some(IpAddr::from([100, 64, 0, 9]));
        for (bound, expected) in [
            ("100.64.0.10:7878", "100.64.0.10:7878"),
            ("127.0.0.1:9000", "100.64.0.9:9000"),
            ("0.0.0.0:7878", "100.64.0.9:7878"),
            ("[::]:7878", "100.64.0.9:7878"),
        ] {
            assert_eq!(advertised(bound.parse().unwrap(), detected).to_string(), expected);
        }
        let offline = advertised("0.0.0.0:7878".parse().unwrap(), || None);
        assert_eq!(offline.to_string(), "127.0.0.1:7878");
        assert!(is_tailscale(&[100, 122, 14, 103].into()));
        assert!(!is_tailscale(&[100, 1, 1, 1].into()) && !is_tailscale(&[192, 168, 0, 2].into()));
    }
}
