//! What the chat bots (Telegram, Slack) share: running one task per bound node,
//! one queue of questions per chat, and the AI behind them.

use crate::{
    chat,
    discord::shorten,
    discord_gateway::empty_reply,
    error::{AppError, Result},
    settings::{mask, trimmed},
    transfer, AppState,
};
use axum::http::StatusCode;
use kame_protocol::IntegrationTestResult;
use reqwest::{redirect::Policy, Client};
use std::{collections::HashMap, convert::Infallible, future::Future, sync::Mutex, time::Duration};
use tokio::{
    sync::{mpsc, oneshot},
    task::{JoinHandle, JoinSet},
    time::{interval, sleep},
};

/// Unanswered messages per chat; more than that are ignored.
pub(crate) const MAX_QUEUE: usize = 16;
pub(crate) const QUEUE_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub(crate) const FIRST_WAIT: Duration = Duration::from_secs(2);
const MAX_WAIT: Duration = Duration::from_secs(30);
pub(crate) const MAX_ERROR_CHARS: usize = 300;

/// For requests that carry a secret.
pub(crate) fn http_client(timeout: Duration) -> reqwest::Result<Client> {
    // A redirect would hand the secret to somebody else.
    Client::builder().redirect(Policy::none()).timeout(timeout).build()
}

/// What lies behind an error, without the URL, which may hold a token.
pub(crate) fn root_cause(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut cause: &dyn std::error::Error = &error;
    while let Some(source) = cause.source() {
        cause = source;
    }
    cause.to_string()
}

/// Waits before the next attempt to connect, and makes the wait after it longer.
/// Returns whether the bot is to go on.
pub(crate) async fn back_off(
    wait: &mut Duration,
    stop: &mut oneshot::Receiver<Infallible>,
) -> bool {
    tokio::select! {
        _ = stop => return false,
        () = sleep(*wait) => {}
    }
    *wait = (*wait * 2).min(MAX_WAIT);
    true
}

/// Does `work` while calling `typing` at once and then once per `period`.
pub(crate) async fn while_typing<T, F: Future<Output = ()>>(
    period: Duration,
    typing: impl Fn() -> F,
    work: impl Future<Output = T>,
) -> T {
    typing().await;
    let keep_typing = async {
        let mut tick = interval(period);
        tick.tick().await;
        loop {
            tick.tick().await;
            typing().await;
        }
    };
    tokio::select! {
        done = work => done,
        () = keep_typing => unreachable!("never ends"),
    }
}

pub(crate) fn test_result(outcome: Result<String, String>) -> IntegrationTestResult {
    match outcome {
        Ok(message) => IntegrationTestResult { ok: true, message },
        Err(message) => IntegrationTestResult { ok: false, message },
    }
}

struct Running<B> {
    bot: B,
    /// Dropping it ends the task.
    _stop: oneshot::Sender<Infallible>,
    task: JoinHandle<()>,
}

/// The bots of one platform that are online, by node.
pub(crate) struct Manager<B> {
    running: Mutex<HashMap<String, Running<B>>>,
    /// Keeps an older state of the database from being applied after a newer one.
    syncing: tokio::sync::Mutex<()>,
}

impl<B> Default for Manager<B> {
    fn default() -> Self {
        Self { running: Mutex::default(), syncing: Default::default() }
    }
}

impl<B: Clone + PartialEq + Send + 'static> Manager<B> {
    /// Starts and stops bots until they are the wanted ones. Those that did not
    /// change stay connected.
    pub async fn sync<F, T>(
        &self,
        what: &str,
        wanted: impl Future<Output = Result<Vec<(String, B)>>>,
        start: impl Fn(B, oneshot::Receiver<Infallible>) -> F,
    ) where
        F: Future<Output = T> + Send + 'static,
    {
        let _one_at_a_time = self.syncing.lock().await;
        let wanted = match wanted.await {
            Ok(bots) => bots,
            Err(error) => return tracing::warn!(%error, "cannot load the {what} bots"),
        };
        let mut running = self.running.lock().unwrap();
        running.retain(|id, r| {
            !r.task.is_finished() && wanted.iter().any(|(w, bot)| w == id && *bot == r.bot)
        });
        for (node_id, bot) in wanted {
            running.entry(node_id).or_insert_with(|| {
                let (stop, stopped) = oneshot::channel();
                let task = tokio::spawn({
                    let run = start(bot.clone(), stopped);
                    async move {
                        run.await;
                    }
                });
                Running { bot, _stop: stop, task }
            });
        }
    }

    pub fn clear(&self) {
        self.running.lock().unwrap().clear();
    }
}

/// Takes questions and answers them in the background: one after the other in a
/// chat, as they share an AI chat, and independently of other chats.
pub(crate) struct Desk<Q> {
    queues: HashMap<String, mpsc::Sender<Q>>,
    /// Stops when it is dropped.
    workers: JoinSet<()>,
}

impl<Q: Send + 'static> Desk<Q> {
    pub fn new() -> Self {
        Self { queues: HashMap::new(), workers: JoinSet::new() }
    }

    pub fn take<F: Future<Output = ()> + Send + 'static>(
        &mut self,
        chat: &str,
        mut question: Q,
        respond: impl Fn(Q) -> F + Send + 'static,
    ) {
        while self.workers.try_join_next().is_some() {}
        self.queues.retain(|_, tx| !tx.is_closed());
        if let Some(queue) = self.queues.get(chat) {
            match queue.try_send(question) {
                Ok(()) => return,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    tracing::warn!(chat, "too many questions in a chat");
                    return;
                }
                Err(mpsc::error::TrySendError::Closed(q)) => {
                    self.queues.remove(chat);
                    question = q;
                }
            }
        }
        let (tx, mut rx) = mpsc::channel(MAX_QUEUE);
        self.workers.spawn(async move {
            while let Ok(Some(question)) =
                tokio::time::timeout(QUEUE_IDLE_TIMEOUT, rx.recv()).await
            {
                respond(question).await;
            }
            rx.close();
            while let Some(question) = rx.recv().await {
                respond(question).await;
            }
        });
        if tx.try_send(question).is_err() {
            tracing::warn!(chat, "too many questions in a chat");
        }
        self.queues.insert(chat.to_owned(), tx);
    }
}

/// The reply of the node's primary AI in the chat that continues `thread`.
pub(crate) async fn ask(
    core: &AppState,
    source: &str,
    node_id: &str,
    thread: &str,
    text: String,
) -> Result<String> {
    // They copy files without the AI, which is not for everybody in a chat.
    if transfer::slash_command(&text).is_some() {
        return Err(AppError::bad_request("/send and /pull cannot be used from a chat bot."));
    }
    let node = core.store.node(node_id).await?;
    let profile = node.primary_ai_profile_id.as_deref().ok_or_else(|| {
        AppError::new(StatusCode::CONFLICT, format!("{} has no primary AI.", node.name))
    })?;
    let session = core.store.thread_session(source, thread, node_id, profile).await?;
    let reply = chat::send(core.clone(), session.id, text, Vec::new()).await?;
    let content = reply.assistant_message.content;
    if !kame_ai::is_blank(&content) {
        return Ok(content);
    }
    tracing::warn!(
        node_id,
        session_id = reply.assistant_message.session_id,
        usage = ?reply.usage,
        "the AI sent an empty reply"
    );
    Ok(empty_reply(&node.name, &reply.usage))
}

/// What to post when the AI failed.
pub(crate) fn failure(error: &AppError) -> String {
    format!("⚠️ {}", shorten(&error.message, MAX_ERROR_CHARS))
}

/// The secret after an update. A form may send back the masked value it was
/// shown, which changes nothing; an empty one clears it.
pub(crate) fn changed_secret(
    given: Option<String>,
    old: Option<String>,
    field: &str,
) -> Result<Option<String>> {
    let Some(given) = given else { return Ok(old) };
    let given = trimmed(Some(&given));
    if given.is_none() || given != old.as_deref().map(mask) {
        // Anything else could not be sent in an HTTP header or a URL.
        if given.as_ref().is_some_and(|t| !t.bytes().all(|b| b.is_ascii_graphic() && b != b'/')) {
            return Err(AppError::bad_request(format!("{field} contains invalid characters")));
        }
        return Ok(given);
    }
    Ok(old)
}
