//! Main Host server: REST + WebSocket gateway over SQLite.
//!
//! Usable as the `kame-core` binary or embedded (the desktop app does this).

mod activity;
mod ai_update;
mod attachments;
mod automations;
mod bootstrap;
mod bot_chat;
mod browse;
mod browser;
mod chat;
mod checkpoints;
mod compact;
mod computer_session;
mod db;
mod discord;
mod discord_gateway;
mod discord_voice;
mod discovery;
mod error;
mod failover;
mod google;
mod live_sync;
mod mesh;
mod mobile_update;
mod overview;
mod pair;
mod periodic;
mod permissions;
mod persona;
mod ping;
mod preview;
mod project_copy;
mod push;
mod quota;
mod release;
mod remote;
mod remote_exec;
mod routes;
mod settings;
mod shared_memory;
mod slack;
mod store;
mod tasks;
mod telegram;
mod terminal;
mod tools;
mod transfer;
mod update;
mod voice;
mod voice_live;
mod voice_live_files;
mod voice_live_log;
mod wol;
mod workers;
mod worktrees;

use anyhow::{Context, Result};
use discord::DiscordAdapter;
use discord_gateway::DiscordGatewayManager;
use discord_voice::DiscordVoiceManager;
use kame_ai::{AiConfig, Pricing, ProviderFactory};
use kame_browser::Browser;
use kame_node::{computer_use, ComputerUseDriver, Machine};
use kame_protocol::ClientEvent;
use slack::{SlackAdapter, SlackBotManager};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use telegram::{TelegramAdapter, TelegramBotManager};
use tokio::{net::TcpListener, sync::broadcast};

pub use failover::{remote_main_host, RemoteMainHost};
pub use routes::router;
pub use store::Store;
pub use update::AppUpdater;

/// Events a slow WebSocket client may fall behind before it loses some.
const EVENT_BUFFER: usize = 256;

pub struct Core {
    pub store: Store,
    /// The node this process runs on; work on other nodes goes to their own server.
    pub local_node_id: String,
    events: broadcast::Sender<ClientEvent>,
    pub(crate) providers: Box<dyn ProviderFactory>,
    pub(crate) computer: Arc<dyn ComputerUseDriver>,
    pub(crate) browser: Browser,
    pub(crate) discord: DiscordAdapter,
    pub(crate) discord_gateway: DiscordGatewayManager,
    pub(crate) discord_voice: DiscordVoiceManager,
    pub(crate) telegram: TelegramAdapter,
    pub(crate) telegram_bots: TelegramBotManager,
    pub(crate) slack: SlackAdapter,
    pub(crate) slack_bots: SlackBotManager,
    pub(crate) google: google::GoogleAdapter,
    pub(crate) push: Arc<push::Push>,
    token: String,
    /// The address it is served on, once it is.
    bound: OnceLock<SocketAddr>,
    /// Sessions with a reply in progress.
    busy: Mutex<HashMap<String, chat::ActiveTurn>>,
    pub(crate) failover: failover::Failover,
    pub(crate) live_sync: live_sync::LiveSync,
    /// Held while looking up and adding servers, so that none is added twice.
    pub(crate) registering: tokio::sync::Mutex<()>,
    /// Held while attaching AIs, so that none is attached twice, and tracks recent misses.
    pub(crate) discovering: tokio::sync::Mutex<discovery::State>,
    pub(crate) workers: workers::Workers,
    pub(crate) quotas: quota::Quotas,
    pub(crate) grants: permissions::Grants,
    pub(crate) updates: update::Updates,
    pub(crate) ai_updates: ai_update::AiUpdates,
    pub(crate) releases: release::Releases,
    pub(crate) repo_ids: worktrees::RepoIds,
    pub(crate) legacy_gates:
        std::sync::Mutex<std::collections::HashMap<String, Arc<computer_use::ExecutionGate>>>,
    pub(crate) computer_gate: Arc<computer_use::ExecutionGate>,
    pub(crate) computer_sessions: computer_session::ComputerSessions,
    pub(crate) fast_planners: voice_live::fast_cu::Pool,
    pub(crate) live_sessions: voice_live::LiveSessionStore,
}

pub type AppState = Arc<Core>;

impl Core {
    /// Opens (creating if needed) the database in `data_dir` and registers this machine.
    pub async fn open(
        data_dir: &Path,
        token: String,
        providers: Box<dyn ProviderFactory>,
    ) -> Result<AppState> {
        let machine = Machine::current();
        Self::open_on(data_dir, token, providers, &machine, computer_use::platform_driver()).await
    }

    /// Like [`Core::open`], for a given machine identity and desktop driver.
    pub async fn open_on(
        data_dir: &Path,
        token: String,
        providers: Box<dyn ProviderFactory>,
        machine: &Machine,
        computer: Box<dyn ComputerUseDriver>,
    ) -> Result<AppState> {
        std::fs::create_dir_all(data_dir)
            .with_context(|| format!("cannot create {}", data_dir.display()))?;
        let store = Store::new(db::open(&data_dir.join("kame.db")).await?, data_dir.to_owned());
        let local_node_id = bootstrap::run(&store, machine, providers.as_ref()).await?;
        store.fail_interrupted_transfers().await?;
        automations::fail_interrupted(&store).await?;
        workers::fail_interrupted(&store).await?;
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let browser = Browser::new({
            let events = events.clone();
            move |state| {
                let _ = events.send(ClientEvent::BrowserUpdated(state));
            }
        });
        Ok(Arc::new(Self {
            store,
            local_node_id,
            events,
            providers,
            computer: computer.into(),
            browser,
            discord: DiscordAdapter::new()?,
            discord_gateway: Default::default(),
            discord_voice: Default::default(),
            telegram: TelegramAdapter::new()?,
            telegram_bots: Default::default(),
            slack: SlackAdapter::new()?,
            slack_bots: Default::default(),
            google: google::GoogleAdapter::new()?,
            push: Arc::new(push::Push::new()?),
            token,
            bound: OnceLock::new(),
            busy: Mutex::default(),
            failover: Default::default(),
            live_sync: Default::default(),
            registering: Default::default(),
            discovering: Default::default(),
            workers: Default::default(),
            quotas: Default::default(),
            grants: Default::default(),
            updates: Default::default(),
            ai_updates: Default::default(),
            releases: Default::default(),
            repo_ids: Default::default(),
            legacy_gates: Default::default(),
            computer_gate: Default::default(),
            computer_sessions: Default::default(),
            fast_planners: Default::default(),
            live_sessions: Default::default(),
        }))
    }

    /// Sends bot requests to another server than Discord's, such as a proxy or a
    /// stand-in. Only the first call has an effect.
    pub fn set_discord_api(&self, base_url: &str) {
        self.discord.set_api(base_url);
    }

    /// Sends Telegram bot requests to another server than Telegram's.
    pub fn set_telegram_api(&self, base_url: &str) {
        self.telegram.set_api(base_url);
    }

    /// Sends Slack requests to another server than Slack's.
    pub fn set_slack_api(&self, base_url: &str) {
        self.slack.set_api(base_url);
    }

    /// Sends Google requests to another server than Google's.
    pub fn set_google_api(&self, base_url: &str) {
        self.google.set_api(base_url);
    }

    /// Sends pushes, and asks for the access to do so, through another server than
    /// Google's.
    pub fn set_push_api(&self, base_url: &str) {
        self.push.set_api(base_url);
    }

    /// What an AI on this server gets from Google. For tests.
    #[doc(hidden)]
    pub async fn ask_google(
        &self,
        request: kame_protocol::GoogleRequest,
    ) -> Result<kame_protocol::GoogleReply> {
        Ok(google::ask(self, request).await?)
    }

    /// Looks for new mail and upcoming events right away. For tests.
    #[doc(hidden)]
    pub async fn tell_of_google_once(&self) -> Result<()> {
        Ok(push::tell_of_google(self).await?)
    }

    /// Whether AIs on this server are told about Google. For tests.
    #[doc(hidden)]
    pub async fn is_google_connected(&self) -> bool {
        google::is_connected(self).await
    }

    /// Looks for new AIs here and on other nodes right away. For tests.
    #[doc(hidden)]
    pub async fn watch_ais_once(&self) {
        discovery::watch_once(self).await;
    }

    /// Runs the Discord voice bridge from another directory than the default one,
    /// such as a stand-in. Only the first call has an effect.
    pub fn set_discord_voice_bridge(&self, dir: &Path) {
        self.discord_voice.set_bridge_dir(dir);
    }

    /// Looks for the session logs of agent CLIs in another home directory than
    /// the user's. Only the first call has an effect.
    pub fn set_cli_home(&self, home: &Path) {
        self.quotas.set_home(home);
    }

    /// Updates this server with another command than `KAME_UPDATE_CMD`. Only the
    /// first call has an effect.
    pub fn set_update_command(&self, command: &str) {
        self.updates.set_command(command);
    }

    /// Has remote updates install a new version of the desktop app that this
    /// server runs in. Only the first call has an effect.
    pub fn set_app_updater(&self, updater: update::AppUpdater) {
        self.updates.set_app_updater(updater);
    }

    /// The address this is served on, or the default one before it is.
    fn address(&self) -> SocketAddr {
        let default = SocketAddr::from((Ipv4Addr::LOCALHOST, kame_protocol::DEFAULT_PORT));
        self.bound.get().copied().unwrap_or(default)
    }

    /// The environment in which the `kame` CLI talks to this server.
    fn cli_env(&self) -> Vec<(String, String)> {
        let url = local_url(self.address());
        // `KAME_SERVER` is the name the CLI has always used for the address.
        [("KAME_URL", url.clone()), ("KAME_SERVER", url), ("KAME_TOKEN", self.token.clone())]
            .map(|(name, value)| (name.to_owned(), value))
            .into()
    }

    fn emit(&self, event: ClientEvent) {
        // An error only means that no client is connected.
        let _ = self.events.send(event);
    }
}

/// Provider configuration: `<data_dir>/kame.env` for keys, `KAME_PRICING` for prices.
pub fn ai_config(data_dir: &Path) -> Result<AiConfig> {
    let secrets = match std::fs::read_to_string(data_dir.join("kame.env")) {
        Ok(text) => parse_env(&text),
        Err(_) => HashMap::new(),
    };
    let pricing = match std::env::var_os("KAME_PRICING").map(PathBuf::from) {
        Some(path) => Pricing::from_toml(
            &std::fs::read_to_string(&path)
                .with_context(|| format!("cannot read {}", path.display()))?,
        )?,
        None => Pricing::default(),
    };
    Ok(AiConfig { secrets, pricing })
}

fn parse_env(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.trim().trim_start_matches("export ").split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().trim_matches(['"', '\'']).to_owned()))
        .collect()
}

/// Opens the core with the user's configuration, ready for [`serve`].
pub async fn open_default(data_dir: &Path) -> Result<AppState> {
    let token = kame_node::paths::ensure_token(data_dir)?;
    tools::start(data_dir);
    Core::open(data_dir, token, Box::new(ai_config(data_dir)?)).await
}

/// The URL for connecting to a listener from the same machine.
fn local_url(mut address: SocketAddr) -> String {
    if address.ip().is_unspecified() {
        address.set_ip(match address {
            SocketAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
            SocketAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
        });
    }
    format!("http://{address}")
}

/// Serves until the listener fails or the future is dropped.
pub async fn serve(listener: TcpListener, core: AppState) -> Result<()> {
    serve_also(listener, None, core).await
}

/// Like [`serve`], answering on `loopback` as well: the address that the app and
/// the CLI on this machine try, when `listener` has only a network address.
pub async fn serve_also(
    listener: TcpListener,
    loopback: Option<TcpListener>,
    core: AppState,
) -> Result<()> {
    let address: SocketAddr = listener.local_addr()?;
    let _ = core.bound.set(address);
    tracing::info!(%address, node = core.local_node_id, "kame-core listening");
    let app = router(core.clone());
    let _monitor = failover::spawn_failover_monitor(core.clone());
    let _shared_memory = shared_memory::spawn_sync(core.clone());
    let _live_sync = live_sync::spawn_sync(core.clone());
    let _google = google::spawn_sync(core.clone());
    let _push = push::spawn_sync(core.clone());
    let _google_alerts = push::spawn_google_alerts(core.clone());
    let _releases = release::spawn_check(core.clone());
    let _ai_updates = ai_update::spawn_check(core.clone());
    let _worktrees = worktrees::spawn_watch(core.clone());
    let _discovery = discovery::spawn_watch(core.clone());
    // Stops when it is dropped.
    let _scheduler = automations::spawn_automation_scheduler(core.clone());
    let _bots = discord_gateway::StopOnDrop(core.clone());
    let _telegram = telegram::StopOnDrop(core.clone());
    let _slack = slack::StopOnDrop(core.clone());
    core.discord_gateway.sync(&core).await;
    core.telegram_bots.sync(&core).await;
    core.slack_bots.sync(&core).await;
    let local = async {
        match loopback {
            Some(listener) => axum::serve(listener, app.clone()).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        result = axum::serve(listener, app.clone()) => result.map_err(Into::into),
        result = local => result.map_err(Into::into),
        () = bootstrap::expire_heartbeats(core) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_url_is_reachable() {
        let url = |address: &str| local_url(address.parse().unwrap());
        assert_eq!(url("0.0.0.0:7878"), "http://127.0.0.1:7878");
        assert_eq!(url("[::]:1"), "http://[::1]:1");
        assert_eq!(url("100.64.0.1:7878"), "http://100.64.0.1:7878");
    }

    #[test]
    fn env_file() {
        let env = parse_env("# keys\nexport A=\"1\"\nB = two=2\n\nnonsense");
        assert_eq!(env["A"], "1");
        assert_eq!(env["B"], "two=2");
        assert_eq!(env.len(), 2);
    }
}
