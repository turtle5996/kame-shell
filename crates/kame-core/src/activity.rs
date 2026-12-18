use crate::{error::Result, AppState};
use kame_protocol::ClientEvent;

/// Work in progress on a node. Clients are told when it starts, and again when
/// this is dropped, however the work ended.
pub(crate) struct Activity {
    core: AppState,
    from_node_id: String,
    to_node_id: String,
    kind: &'static str,
}

impl Activity {
    /// Work on this machine is handed out by the Main Host. Other machines get it
    /// from this one.
    pub async fn begin(core: &AppState, to_node_id: &str, kind: &'static str) -> Result<Self> {
        let from_node_id = if to_node_id == core.local_node_id {
            core.store.main_host_id().await?
        } else {
            core.local_node_id.clone()
        };
        let activity =
            Self { core: core.clone(), from_node_id, to_node_id: to_node_id.to_owned(), kind };
        activity.emit(true);
        Ok(activity)
    }

    fn emit(&self, active: bool) {
        self.core.emit(ClientEvent::NodeActivity {
            from_node_id: self.from_node_id.clone(),
            to_node_id: self.to_node_id.clone(),
            kind: self.kind.to_owned(),
            active,
        });
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        self.emit(false);
    }
}
