use serde::{Deserialize, Serialize};
use std::fmt;

/// A server as others in the cluster reach it. Its token is not in `Debug`.
#[derive(Clone, Serialize, Deserialize)]
pub struct MeshPeer {
    /// The node's id on the server that sends this; others may know it by another.
    pub id: String,
    pub name: String,
    /// Text, so that one unknown OS does not make the whole list unreadable.
    pub os: String,
    /// `host:port`, or a URL when it was registered as one.
    pub address: String,
    pub api_token: String,
    pub is_main_host: bool,
    pub has_gui: bool,
    /// Its main AI ("sun"), by the sender's id for it. Only the sender tells its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_ai_profile_id: Option<String>,
    #[serde(default)]
    pub wol_enabled: bool,
    /// Without it the sender knows no Wake-on-LAN settings, or is an older version.
    #[serde(default)]
    pub wol_mac: Option<String>,
    #[serde(default)]
    pub wol_broadcast: Option<String>,
    /// By the sender's id for it.
    #[serde(default)]
    pub wol_relay_node_id: Option<String>,
}

impl fmt::Debug for MeshPeer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeshPeer")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("os", &self.os)
            .field("address", &self.address)
            .field("api_token", &"[redacted]")
            .field("is_main_host", &self.is_main_host)
            .field("has_gui", &self.has_gui)
            .field("primary_ai_profile_id", &self.primary_ai_profile_id)
            .field("wol_enabled", &self.wol_enabled)
            .field("wol_mac", &self.wol_mac)
            .field("wol_broadcast", &self.wol_broadcast)
            .field("wol_relay_node_id", &self.wol_relay_node_id)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeshSyncRequest {
    /// Every server the sender knows, with itself and the receiver.
    pub peers: Vec<MeshPeer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshSyncResult {
    pub added: usize,
    pub updated: usize,
    pub skipped_self: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshBroadcastResult {
    /// The servers it was sent to, which are the synced and the failed ones.
    pub total_peers: usize,
    pub synced_nodes: Vec<String>,
    pub failed_nodes: Vec<MeshBroadcastFailure>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshBroadcastFailure {
    pub node_id: String,
    pub error: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_not_printed() {
        let peer = MeshPeer {
            id: "nas".into(),
            name: "NAS".into(),
            os: "linux".into(),
            address: "100.64.0.1:7878".into(),
            api_token: "s3cret".into(),
            is_main_host: false,
            has_gui: false,
            primary_ai_profile_id: None,
            wol_enabled: false,
            wol_mac: None,
            wol_broadcast: None,
            wol_relay_node_id: None,
        };
        let text = format!("{:?}", MeshSyncRequest { peers: vec![peer] });
        assert!(text.contains("100.64.0.1") && !text.contains("s3cret"), "{text}");
    }

    #[test]
    fn peers_of_older_servers_have_no_wake_on_lan() {
        let peer = r#"{"id":"nas","name":"NAS","os":"linux","address":"nas","api_token":"t",
            "is_main_host":false,"has_gui":false}"#;
        let peer: MeshPeer = serde_json::from_str(peer).unwrap();
        assert!(!peer.wol_enabled && peer.wol_mac.is_none());
    }
}
