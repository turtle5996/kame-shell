//! Shared DTOs between `kame-core`, `kame-node`, `kame-cli` and the desktop UI.
//!
//! All timestamps are ISO-8601 UTC strings, matching `docs/DATA_MODEL.md`.

mod browser;
mod chat;
mod checkpoints;
mod computer_use;
mod enums;
mod events;
mod failover;
mod files;
mod google;
mod integrations;
mod mesh;
mod models;
mod overview;
mod pair;
mod permissions;
mod persona;
mod settings;
mod shared_memory;
mod tasks;
mod transfer;
mod update;
mod usage;
mod voice;
mod workers;
mod worktrees;

pub use browser::*;
pub use chat::*;
pub use checkpoints::*;
pub use computer_use::*;
pub use enums::*;
pub use events::*;
pub use failover::*;
pub use files::*;
pub use google::*;
pub use integrations::*;
pub use mesh::*;
pub use models::*;
pub use overview::*;
pub use pair::*;
pub use permissions::*;
pub use persona::*;
pub use settings::*;
pub use shared_memory::*;
pub use tasks::*;
pub use transfer::*;
pub use update::*;
pub use usage::*;
pub use voice::*;
pub use workers::*;
pub use worktrees::*;

/// Default port of `kame-core`, used by every client when none is configured.
pub const DEFAULT_PORT: u16 = 7878;
/// Nodes whose last heartbeat is older than this are considered offline.
pub const HEARTBEAT_TIMEOUT_SECS: i64 = 10;
