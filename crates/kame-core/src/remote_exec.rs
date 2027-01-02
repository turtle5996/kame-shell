//! Runs chats, file operations and Computer Use on the `kame-core` of another machine.

use crate::{
    attachments,
    chat::{append_partial, canceled, Cancel},
    error::{AppError, Result},
    permissions,
    remote::{self, Remote},
    store::{is_synced, new_id},
    workers,
    worktrees::{self, same_path},
    AppState, Core,
};
use axum::http::StatusCode;
use futures::{SinkExt, StreamExt};
use kame_protocol::{
    Attachment, CancelResponse, ClientEvent, ComputerUseAction, CreateProject, CreateSession, Node,
    PermissionRequest, PostMessage, PostMessageResponse, Project, Role, Session, SetComputerUse,
    SwitchModel, Worktree,
};
use reqwest::{Method, RequestBuilder};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use std::time::Duration;
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::{connect_async, tungstenite::Message as Frame};

/// An agent may work on one message for a long time. A server that went away is
/// noticed much earlier, by the TCP keepalive.
const CHAT_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
/// Enough for the largest attachment over a slow link.
pub(crate) const UPLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Longer than a remote screenshot may take.
pub(crate) const ACTION_TIMEOUT: Duration = Duration::from_secs(45);
/// Copying or deleting a large folder takes a while.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// The user waits for this one.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

/// A chat waits this long for its live events, and goes on without them.
const RELAY_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const RELAY_CLOSE_TIMEOUT: Duration = Duration::from_millis(500);

/// Marks the sessions that another server started here.
pub(crate) const SESSION_SOURCE: &str = "remote";

impl Remote {
    pub async fn execute<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
        timeout: Duration,
    ) -> Result<T> {
        let reply = self.send(self.request(method, path).json(body).timeout(timeout)).await?;
        self.decode(reply)
    }

    pub fn decode<T: DeserializeOwned>(&self, value: Value) -> Result<T> {
        serde_json::from_value(value).map_err(|_| self.unrecognized())
    }

    /// The remote node's id for itself, which can differ from the one used here.
    pub(crate) async fn own_id(&self) -> Result<String> {
        Ok(self.own_node().await?.ok_or_else(|| self.unrecognized())?.id)
    }

    /// The remote's id of a project that is registered here, adding the project
    /// there on first use.
    async fn project_id(&self, core: &Core, own_id: &str, project: &Project) -> Result<String> {
        let known: Vec<Project> = self.decode(self.call(Method::GET, "/projects", None).await?)?;
        let found = known
            .into_iter()
            .find(|p| p.node_id == own_id && same_path(&p.root_path, &project.root_path));
        if let Some(found) = found {
            return Ok(found.id);
        }
        let new = CreateProject {
            name: project.name.clone(),
            root_path: project.root_path.clone(),
            node_id: Some(own_id.to_owned()),
            ..Default::default()
        };
        let added: Result<Project> =
            self.execute(Method::POST, "/projects", &new, ACTION_TIMEOUT).await;
        let added = added.map_err(|e| match e.status {
            StatusCode::CONFLICT => AppError::conflict(format!(
                "`{}` is already a project on that server under its real path; register it here with the same path",
                project.root_path
            )),
            _ => e,
        })?;
        // The remote resolves links, so its path is the one to find it by.
        core.store.set_project_root(&project.id, &added.root_path).await?;
        Ok(added.id)
    }

    /// The remote's id of a worktree, by the remote's id of its project.
    async fn find_worktree(&self, project_id: &str, path: &str) -> Result<Option<String>> {
        let path_there = format!("/projects/{project_id}/worktrees");
        let known: Vec<Worktree> = self.decode(self.call(Method::GET, &path_there, None).await?)?;
        Ok(known.into_iter().find(|w| same_path(&w.path, path)).map(|w| w.id))
    }

    /// Like [`Self::find_worktree`], for one that has to exist. Without it, the
    /// remote would use the project's own checkout instead.
    async fn worktree_id(&self, project_id: &str, worktree: &Worktree) -> Result<String> {
        self.find_worktree(project_id, &worktree.path).await?.ok_or_else(|| {
            let message = format!("원격 서버에 워크트리가 없습니다: {}", worktree.path);
            AppError::new(StatusCode::NOT_FOUND, message)
        })
    }

    /// Registers a project there, including the creation of its directory. One that
    /// is registered already is returned as it is.
    pub async fn create_project(&self, new: &CreateProject) -> Result<Project> {
        let node_id = self.own_id().await?;
        // Our AIs go by other ids there.
        let new = CreateProject {
            node_id: Some(node_id.clone()),
            default_ai_profile_id: None,
            ..new.clone()
        };
        match self.execute(Method::POST, "/projects", &new, ACTION_TIMEOUT).await {
            Err(error) if error.status == StatusCode::CONFLICT => {
                // The directory exists by now, so the remote can tell its real path.
                let path = self.browse(&new.root_path).await?.current_path;
                let known = self.call(Method::GET, "/projects", None).await?;
                let known: Vec<Project> = self.decode(known)?;
                known.into_iter().find(|p| p.node_id == node_id && p.root_path == path).ok_or(error)
            }
            result => result,
        }
    }

    /// Like [`Self::project_id`], for a single lookup.
    pub async fn own_project_id(&self, core: &Core, project: &Project) -> Result<String> {
        self.project_id(core, &self.own_id().await?, project).await
    }

    /// Continues the session on the remote that belongs to a local one, or starts it.
    async fn session_id(&self, core: &Core, session: &Session) -> Result<String> {
        let ai_profile_id = self.profile_id(&session.ai_profile_id)?;
        if let Some(id) = core.store.remote_session_id(&session.id).await? {
            let current = SwitchModel {
                ai_profile_id: Some(ai_profile_id.clone()),
                model: Some(session.model.clone().unwrap_or_default()),
                effort: Some(session.effort.clone().unwrap_or_default()),
            };
            match self.set_model(&id, &current).await {
                // The remote lost it, e.g. with its database.
                Err(error) if error.status == StatusCode::NOT_FOUND => {}
                result => return result.map(|()| id),
            }
        }
        let own_id = self.own_id().await?;
        let (mut project_id, mut worktree_id) = (None, None);
        if let Some(id) = &session.project_id {
            let project = core.store.project(id).await?;
            let worktree = session.worktree_id.clone();
            let worktree = worktrees::scope(&core.store, &project, worktree).await?;
            let there = self.project_id(core, &own_id, &project).await?;
            if let Some(worktree) = worktree {
                worktree_id = Some(self.worktree_id(&there, &worktree).await?);
            }
            project_id = Some(there);
        }
        let new = CreateSession {
            ai_profile_id,
            project_id,
            worktree_id,
            node_id: Some(own_id),
            source: Some(SESSION_SOURCE.into()),
        };
        let created: Session =
            self.execute(Method::POST, "/sessions", &new, ACTION_TIMEOUT).await?;
        if session.model.is_some() || session.effort.is_some() {
            let change = SwitchModel {
                ai_profile_id: None,
                model: session.model.clone(),
                effort: session.effort.clone(),
            };
            self.set_model(&created.id, &change).await?;
        }
        core.store.set_remote_session_id(session, &created.id).await?;
        Ok(created.id)
    }

    async fn set_model(&self, session_id: &str, change: &SwitchModel) -> Result<()> {
        let path = format!("/sessions/{session_id}/model");
        let _: Session = self.execute(Method::PATCH, &path, change, ACTION_TIMEOUT).await?;
        Ok(())
    }

    /// What the remote calls a profile. Ids that were not copied from anywhere
    /// mean the remote's own profile of that name.
    fn profile_id(&self, id: &str) -> Result<String> {
        let own = id.strip_prefix(self.node_id()).and_then(|rest| rest.strip_prefix(':'));
        match own {
            Some(own) => Ok(own.to_owned()),
            None if is_synced(id) => Err(AppError::bad_request(format!(
                "the AI `{id}` does not run on node `{}`",
                self.node_id()
            ))),
            None => Ok(id.to_owned()),
        }
    }

    /// Stops the reply there, which goes on even without anyone waiting for it.
    /// The turn here ends in any case, so problems are only logged.
    async fn cancel(&self, session_id: &str) {
        let path = format!("/sessions/{session_id}/cancel");
        let attempts = async {
            for _ in 0..3 {
                let reply = self.call(Method::POST, &path, None).await?;
                if self.decode::<CancelResponse>(reply)?.canceled {
                    break;
                }
                // The message may have been on its way only, or is answered by now.
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Ok::<_, AppError>(())
        };
        match tokio::time::timeout(CANCEL_TIMEOUT, attempts).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "cannot cancel the remote chat"),
            Err(_) => tracing::warn!("canceling the remote chat timed out"),
        }
    }

    pub async fn set_computer_use(&self, enabled: bool) -> Result<Node> {
        let path = format!("/nodes/{}/computer-use", self.own_id().await?);
        let body = SetComputerUse { computer_use_enabled: enabled };
        self.decode(self.execute(Method::PATCH, &path, &body, ACTION_TIMEOUT).await?)
    }

    async fn computer_v2<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<Option<T>> {
        let path = format!("/nodes/{}/computer-use/{path}", self.own_id().await?);
        let request = self.request(Method::POST, &path).json(body).timeout(ACTION_TIMEOUT);
        self.probe_computer(request).await?.map(|v| self.decode(v)).transpose()
    }

    pub async fn computer_act(
        &self,
        req: &kame_protocol::ComputerActRequest,
    ) -> Result<Option<kame_protocol::ComputerActResponse>> {
        let path = format!("/nodes/{}/computer-use/act", self.own_id().await?);
        self.send_act(&path, req, ACTION_TIMEOUT).await
    }

    pub async fn computer_lease(
        &self,
        req: &kame_protocol::ComputerLeaseRequest,
    ) -> Result<Option<kame_protocol::ComputerLeaseResponse>> {
        self.computer_v2("lease", req).await
    }

    pub async fn computer_fence(
        &self,
        req: &kame_protocol::ComputerFenceRequest,
    ) -> Result<Option<()>> {
        self.computer_v2("fence", req).await
    }

    pub async fn use_computer_at(&self, own_id: &str, action: &ComputerUseAction) -> Result<Value> {
        let path = format!("/nodes/{own_id}/computer-use");
        self.execute(Method::POST, &path, action, ACTION_TIMEOUT).await
    }
}

/// Passes on what happens in a session of the remote while it answers. Ends when it
/// is dropped.
struct Relay {
    /// Closed to end the task.
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl Relay {
    /// Returns once events are coming in, or when there is no hope for any: they are
    /// only a preview of the reply, so the chat works without them.
    async fn start(
        core: &AppState,
        remote: &Remote,
        session: &Session,
        remote_id: &str,
        message_id: &str,
    ) -> Option<Self> {
        // Never logged, as it contains the token.
        let url = match remote.socket_url("/ws/client", &[]) {
            Ok(url) => url,
            Err(error) => {
                tracing::warn!(%error, node = remote.node_id(), "cannot stream the remote chat");
                return None;
            }
        };
        let (stop, stopped) = oneshot::channel();
        let (ready, listening) = oneshot::channel();
        let relayed = Relayed {
            core: core.clone(),
            remote: remote.clone(),
            session: session.clone(),
            remote_id: remote_id.to_owned(),
            message_id: message_id.to_owned(),
        };
        let task = tokio::spawn(async move { relay(&relayed, url.as_str(), ready, stopped).await });
        let relay = Self { stop, task };
        if timeout(RELAY_CONNECT_TIMEOUT, listening).await.is_ok_and(|ready| ready.is_ok()) {
            return Some(relay);
        }
        tracing::warn!(node = remote.node_id(), "the remote chat is not streamed");
        None
    }

    /// Nothing is passed on after this, so that no delta follows the whole reply.
    async fn finish(self) {
        drop(self.stop);
        let _ = self.task.await;
    }
}

/// The chat that a [`Relay`] is for.
struct Relayed {
    core: AppState,
    remote: Remote,
    session: Session,
    /// The session as the remote calls it.
    remote_id: String,
    /// The reply as it is called here.
    message_id: String,
}

async fn relay(
    relayed: &Relayed,
    url: &str,
    ready: oneshot::Sender<()>,
    mut stopped: oneshot::Receiver<()>,
) {
    let Relayed { core, remote, session, remote_id, message_id } = relayed;
    let connected = tokio::select! {
        _ = &mut stopped => return,
        connected = connect_async(url) => connected,
    };
    let mut socket = match connected {
        Ok((socket, _)) => socket,
        Err(error) => {
            tracing::warn!(%error, node = session.node_id, "cannot connect to the remote's events");
            return;
        }
    };
    let mut ready = Some(ready);
    let mut remote_map: Option<(Option<String>, std::collections::HashMap<String, String>)> = None;
    loop {
        let frame = tokio::select! {
            biased;
            _ = &mut stopped => break,
            frame = socket.next() => frame,
        };
        let text = match frame {
            Some(Ok(Frame::Text(text))) => text,
            Some(Ok(Frame::Close(_))) | None => {
                tracing::warn!(node = session.node_id, "the remote ended its events");
                return;
            }
            Some(Ok(_)) => continue,
            Some(Err(error)) => {
                tracing::warn!(%error, node = session.node_id, "lost the remote's events");
                return;
            }
        };
        // The first event is part of a snapshot, sent after the remote subscribed us.
        if let Some(ready) = ready.take() {
            let _ = ready.send(());
        }
        // A newer server may have events that are unknown here.
        match serde_json::from_str(&text) {
            Ok(ClientEvent::MessageDelta { session_id, text, .. }) if session_id == *remote_id => {
                append_partial(core, &session.id, &text);
                core.emit(ClientEvent::MessageDelta {
                    session_id: session.id.clone(),
                    message_id: message_id.clone(),
                    text,
                });
            }
            Ok(ClientEvent::PermissionRequested {
                id,
                session_id,
                node_id,
                ai_profile_id,
                tool_name,
                prompt,
                created_at,
            }) if session_id == *remote_id => {
                let request = PermissionRequest {
                    id,
                    session_id,
                    node_id,
                    ai_profile_id,
                    tool_name,
                    prompt,
                    status: "pending".into(),
                    created_at,
                    decided_at: None,
                };
                permissions::adopt(core, session, request).await;
            }
            Ok(ClientEvent::WorkerUpdated(worker)) => {
                if remote_map.is_none() {
                    let own_id = remote.own_id().await.ok();
                    let local_projects = core.store.projects().await.unwrap_or_default();
                    let remote_projects: Vec<Project> = remote
                        .call(Method::GET, "/projects", None)
                        .await
                        .ok()
                        .and_then(|v| remote.decode(v).ok())
                        .unwrap_or_default();
                    let map =
                        workers::project_map(&local_projects, &session.node_id, &remote_projects);
                    remote_map = Some((own_id, map));
                }
                let (own_id, map) = remote_map.as_ref().unwrap();
                let mapped =
                    workers::map_remote_worker(worker, &session.node_id, own_id.as_deref(), map);
                core.emit(ClientEvent::WorkerUpdated(mapped));
            }
            _ => {}
        }
    }
    let _ = timeout(RELAY_CLOSE_TIMEOUT, socket.send(Frame::Close(None))).await;
}

/// Has the remote answer a message, and keeps a copy of the turn here.
pub(crate) async fn chat(
    core: &AppState,
    remote: &Remote,
    session: &Session,
    (message_id, content, attachments): (&str, &str, &[Attachment]),
    cancel: Cancel,
) -> Result<PostMessageResponse> {
    let store = &core.store;
    let user_message =
        store.add_message_with(&new_id(), &session.id, Role::User, content, attachments).await?;
    let mut asked = None;
    let exchange = async {
        let id = remote.session_id(core, session).await?;
        // The AI there can only read files of its own machine.
        let mut uploaded = Vec::new();
        for attachment in attachments {
            let upload = attachments::to_upload(core, attachment).await?;
            let there: Attachment =
                remote.execute(Method::POST, "/attachments", &upload, UPLOAD_TIMEOUT).await?;
            uploaded.push(there);
        }
        let body = PostMessage { content: content.to_owned(), attachments: uploaded };
        let path = format!("/sessions/{id}/messages");
        let relay = Relay::start(core, remote, session, &id, message_id).await;
        asked = Some(id);
        // Marked, so that only this server tells the user's phones of the reply.
        let request = remote.request(Method::POST, &path).header(workers::FORWARDED, "1");
        let reply = remote.send(request.json(&body).timeout(CHAT_TIMEOUT)).await;
        let reply: Result<PostMessageResponse> = reply.and_then(|reply| remote.decode(reply));
        if let Some(relay) = relay {
            relay.finish().await;
        }
        reply
    };
    let Some(reply) = cancel.guard(exchange).await else {
        if let Some(id) = asked {
            remote.cancel(&id).await;
        }
        return Err(canceled());
    };
    if let Some(id) = &asked {
        permissions::mirror(core, remote, session, id).await;
    }
    let reply = match reply {
        Ok(reply) => reply,
        Err(error) if error.status == StatusCode::CONFLICT => {
            if let Err(del_err) = store.delete_message(&user_message.id).await {
                tracing::warn!(
                    error = %del_err,
                    message_id = user_message.id,
                    "cannot remove rejected remote message"
                );
            }
            return Err(error);
        }
        Err(error) => return Err(error),
    };
    let usage = reply.usage;
    let text = &reply.assistant_message.content;
    let assistant_message =
        store.add_message(message_id, &session.id, Role::Assistant, text).await?;
    store.record_usage(session, &usage).await?;
    core.emit(ClientEvent::MessageDone(assistant_message.clone()));
    core.emit(ClientEvent::UsageRecorded { session_id: session.id.clone(), usage: usage.clone() });
    Ok(PostMessageResponse { user_message, assistant_message, usage })
}

/// The server that has the files of a project, and what it calls the project.
pub(crate) struct RemoteProject {
    remote: Remote,
    project_id: String,
    /// The remote's id, too. `None` for the project's own checkout.
    pub worktree_id: Option<String>,
}

impl RemoteProject {
    /// `None` if the files are on this machine.
    pub async fn of(core: &Core, project: &Project) -> Result<Option<Self>> {
        let Some(remote) = remote::of(core, &project.node_id).await? else { return Ok(None) };
        let project_id = remote.own_project_id(core, project).await?;
        Ok(Some(Self { remote, project_id, worktree_id: None }))
    }

    pub async fn in_worktree(mut self, worktree: Option<&Worktree>) -> Result<Self> {
        self.worktree_id = match worktree {
            Some(worktree) => Some(self.remote.worktree_id(&self.project_id, worktree).await?),
            None => None,
        };
        Ok(self)
    }

    pub async fn find_worktree(&self, path: &str) -> Result<Option<String>> {
        self.remote.find_worktree(&self.project_id, path).await
    }

    fn request(&self, method: Method, rest: &str, timeout: Duration) -> RequestBuilder {
        let path = format!("/projects/{}{rest}", self.project_id);
        self.remote.request(method, &path).timeout(timeout)
    }

    /// `rest` continues the URL of the project.
    pub async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        rest: &str,
        body: Option<&impl Serialize>,
        timeout: Duration,
    ) -> Result<T> {
        let mut request = self.request(method, rest, timeout);
        if let Some(id) = &self.worktree_id {
            request = request.query(&[("worktree_id", id)]);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        self.remote.decode(self.remote.send(request).await?)
    }

    /// Like [`Self::call`], as there is nothing in the answer.
    pub async fn delete(&self, rest: &str, timeout: Duration) -> Result<()> {
        self.remote.fetch(self.request(Method::DELETE, rest, timeout), 4096).await.map(drop)
    }
}

/// A path in a project on another machine.
pub(crate) struct RemoteFile {
    remote: Remote,
    own_id: String,
    project_id: String,
    worktree_id: Option<String>,
    path: String,
}

impl RemoteFile {
    /// `project_id` may be ours or the remote's own, which is told apart by
    /// whether it is registered here. `worktree_id` has to be of the same server.
    pub async fn open(
        core: &Core,
        remote: Remote,
        node: &Node,
        project_id: String,
        worktree_id: Option<String>,
        path: String,
    ) -> Result<Self> {
        let project = match core.store.project(&project_id).await {
            Ok(project) if project.node_id != node.id => {
                return Err(AppError::bad_request("the project is on a different node"));
            }
            Ok(project) => Some(project),
            Err(error) if error.status == StatusCode::NOT_FOUND => None,
            Err(error) => return Err(error),
        };
        let own_id = remote.own_id().await?;
        let (project_id, worktree_id) = match project {
            Some(project) => {
                let worktree = worktrees::scope(&core.store, &project, worktree_id).await?;
                let there = remote.project_id(core, &own_id, &project).await?;
                let worktree_id = match worktree {
                    Some(worktree) => Some(remote.worktree_id(&there, &worktree).await?),
                    None => None,
                };
                (there, worktree_id)
            }
            None => (project_id, worktree_id),
        };
        Ok(Self { remote, own_id, project_id, worktree_id, path })
    }

    /// A request whose query tells which file is meant.
    fn request(&self, method: Method, url: &str) -> RequestBuilder {
        let query = [("project_id", &self.project_id), ("path", &self.path)];
        let request = self.remote.request(method, url).query(&query);
        match &self.worktree_id {
            Some(id) => request.query(&[("worktree_id", id)]),
            None => request,
        }
    }

    /// `operation` is the rest of the URL, e.g. `files/tree`.
    pub async fn call(
        &self,
        method: Method,
        operation: &str,
        body: Option<&impl Serialize>,
    ) -> Result<Value> {
        let url = format!("/nodes/{}/{operation}", self.own_id);
        let mut request = self.request(method, &url).timeout(ACTION_TIMEOUT);
        if let Some(body) = body {
            request = request.json(body);
        }
        self.remote.send(request).await
    }

    /// Raw bytes of this file, up to `kame_protocol::MAX_TRANSFER_BYTES`.
    /// Uses `/transfers/content` for the main checkout so older servers work too.
    pub async fn download(&self) -> Result<(String, Vec<u8>)> {
        let max = kame_protocol::MAX_TRANSFER_BYTES as usize;
        let url = match &self.worktree_id {
            None => "/transfers/content".to_owned(),
            Some(_) => format!("/nodes/{}/files/download", self.own_id),
        };
        let request = self.request(Method::GET, &url).timeout(Duration::from_secs(15 * 60));
        let (_headers, bytes) = self.remote.fetch(request, max).await?;
        Ok((self.path.clone(), bytes))
    }

    /// Posts a body that names the project and the worktree itself. They are
    /// replaced by what the remote calls them.
    pub async fn change<T: DeserializeOwned>(
        &self,
        operation: &str,
        body: &impl Serialize,
    ) -> Result<T> {
        let mut body = serde_json::to_value(body).map_err(AppError::internal)?;
        body["project_id"] = self.project_id.as_str().into();
        body["worktree_id"] = self.worktree_id.as_deref().into();
        let url = format!("/nodes/{}/{operation}", self.own_id);
        self.remote.execute(Method::POST, &url, &body, CHANGE_TIMEOUT).await
    }

    pub async fn delete(&self) -> Result<()> {
        let url = format!("/nodes/{}/files", self.own_id);
        let request = self.request(Method::DELETE, &url).timeout(CHANGE_TIMEOUT);
        self.remote.fetch(request, 4096).await.map(drop)
    }
}
