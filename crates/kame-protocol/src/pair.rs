use crate::Os;
use serde::{Deserialize, Serialize};

/// What another server needs to connect to this one. Not `Debug`, as the code
/// contains the API token.
#[derive(Clone, Serialize, Deserialize)]
pub struct PairingInfo {
    /// `kame://pair?host=<host:port>&name=<name>&os=<os>&token=<token>`
    pub pairing_code: String,
    pub host: String,
    pub name: String,
    pub os: Os,
    /// The server only listens on this machine, so others cannot use the code
    /// until it is started with a reachable `KAME_BIND`.
    #[serde(default)]
    pub loopback_only: bool,
}

/// Not `Debug`, as the code contains an API token.
#[derive(Clone, Serialize, Deserialize)]
pub struct PairNodeRequest {
    pub pairing_code: String,
}
