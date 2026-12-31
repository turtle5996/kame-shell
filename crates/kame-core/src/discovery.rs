//! Gives this machine a profile for every AI that can be used on it.

use crate::{
    error::Result,
    remote, settings,
    store::{is_synced, Store},
    AppState, Core,
};
use futures::future::join_all;
use kame_ai::ProviderFactory;
use kame_protocol::*;
use std::{collections::HashSet, time::Duration};
use tokio::{
    task::JoinSet,
    time::{interval_at, Instant, MissedTickBehavior},
};

/// How soon an AI that was just installed shows up by itself.
const WATCH_INTERVAL: Duration = Duration::from_secs(30);

/// State shared across discovery runs on this machine.
#[derive(Default)]
pub(crate) struct State {
    /// Untouched preset profiles whose provider was missing on the previous watch run.
    missing: HashSet<String>,
}

#[derive(Clone, Copy)]
enum Prune {
    /// Drop unusable untouched presets right away.
    Now,
    /// Drop them only once they were missing on the previous watch run as well.
    AfterSecondMiss,
    /// Attach new presets without dropping missing ones (read-only settings refresh).
    Skip,
}

/// A profile that is attached automatically.
struct Preset {
    provider: Provider,
    id: &'static str,
    name: &'static str,
    color: &'static str,
    model: &'static str,
}

const fn preset(
    provider: Provider,
    id: &'static str,
    name: &'static str,
    color: &'static str,
    model: &'static str,
) -> Preset {
    Preset { provider, id, name, color, model }
}

/// Also the order in which the main AI of the node is chosen.
const PRESETS: [Preset; 7] = [
    preset(Provider::ClaudeCli, "claude", "Claude", "#f59e0b", ""),
    preset(Provider::AgyCli, "antigravity", "Antigravity", "#60a5fa", ""),
    preset(Provider::CodexCli, "codex", "Codex", "#10b981", ""),
    preset(Provider::OpencodeCli, "opencode", "OpenCode", "#f472b6", ""),
    preset(Provider::Anthropic, "claude-api", "Claude API", "#f59e0b", "claude-opus-5-5"),
    preset(Provider::Openai, "openai", "OpenAI", "#10b981", "gpt-5"),
    preset(Provider::Ollama, "local", "Local LLM", "#a855f7", "qwen3"),
];

/// Attached by earlier versions, but no longer: the OpenAI API passed for the Codex
/// CLI, and Antigravity covers Gemini. All can still be set up by hand. The
/// provider's name was the id when the usual one was taken.
const RETIRED: [Preset; 6] = [
    preset(Provider::Openai, "codex", "Codex", "#10b981", "gpt-5"),
    preset(Provider::GeminiCli, "gemini", "Gemini", "#38bdf8", ""),
    preset(Provider::GeminiCli, "gemini-cli", "Gemini", "#38bdf8", ""),
    preset(Provider::Google, "gemini", "Gemini", "#38bdf8", "gemini-flash-latest"),
    preset(Provider::Google, "gemini-api", "Gemini API", "#38bdf8", "gemini-flash-latest"),
    preset(Provider::Google, "google", "Gemini API", "#38bdf8", "gemini-flash-latest"),
];

/// Whether a profile is attached for the provider once it can be used.
pub(crate) fn is_preset_provider(provider: Provider) -> bool {
    PRESETS.iter().any(|preset| preset.provider == provider)
}

impl Preset {
    /// The profile is exactly as it was attached, so the user has no stake in it.
    fn is_untouched(&self, p: &AiProfile) -> bool {
        (self.provider, self.id, self.name, self.color, self.model)
            == (p.provider, p.id.as_str(), p.name.as_str(), p.color.as_str(), p.model.as_str())
            && p.voice_id.is_none()
            && p.base_url.is_none()
            // Holds the persona and memories.
            && !p.home_dir.as_ref().is_some_and(|dir| std::path::Path::new(dir).exists())
    }

    fn profile(&self, id: &str, model: Option<&str>, node_id: &str) -> CreateProfile {
        CreateProfile {
            id: Some(id.into()),
            name: self.name.into(),
            color: Some(self.color.into()),
            provider: self.provider,
            model: model.unwrap_or(self.model).into(),
            default_node_id: Some(node_id.into()),
            voice_id: None,
            base_url: None,
        }
    }
}

pub(crate) struct Found {
    /// Providers that can be used right now.
    pub detected: Vec<Provider>,
    /// Profiles or the main AI changed.
    pub changed: bool,
}

/// Profiles that run on this machine, as opposed to those copied from others.
async fn own_profiles(store: &Store, node_id: &str) -> Result<Vec<AiProfile>> {
    let mut profiles = store.profiles().await?;
    profiles.retain(|p| !is_synced(&p.id) && p.default_node_id.as_deref() == Some(node_id));
    Ok(profiles)
}

/// Attaches detected AIs and drops presets that cannot work here. Profiles that
/// were edited or are in use always stay as they are.
pub(crate) async fn run(
    store: &Store,
    factory: &dyn ProviderFactory,
    node_id: &str,
) -> Result<Found> {
    run_with(store, factory, node_id, Prune::Now, None).await
}

async fn run_with(
    store: &Store,
    factory: &dyn ProviderFactory,
    node_id: &str,
    prune: Prune,
    missing: Option<&mut HashSet<String>>,
) -> Result<Found> {
    let usable: Vec<ProviderStatus> =
        settings::list(store, factory).await?.into_iter().filter(|s| s.configured).collect();
    let is_usable = |provider| usable.iter().any(|s| s.provider == provider);
    // Earlier versions left the node out, so the AIs followed the Main Host around.
    let mut changed = store.adopt_profiles(node_id).await?;

    let mut still_missing = HashSet::new();
    for profile in own_profiles(store, node_id).await? {
        let retired = RETIRED.iter().any(|p| p.is_untouched(&profile));
        let unusable_preset =
            !is_usable(profile.provider) && PRESETS.iter().any(|p| p.is_untouched(&profile));
        let drop = if retired {
            true
        } else if !unusable_preset {
            false
        } else {
            let missed_before = missing.as_deref().is_some_and(|m| m.contains(&profile.id));
            match prune {
                Prune::Now => true,
                Prune::Skip => {
                    // Keep prior miss state without advancing it on a settings read.
                    if missed_before {
                        still_missing.insert(profile.id.clone());
                    }
                    false
                }
                Prune::AfterSecondMiss => {
                    if missed_before {
                        true
                    } else {
                        still_missing.insert(profile.id.clone());
                        false
                    }
                }
            }
        };
        if drop {
            changed |= store.delete_unused_profile(&profile.id).await?;
        }
    }
    if let Some(missing) = missing {
        *missing = still_missing;
    }

    let own = own_profiles(store, node_id).await?;
    for preset in &PRESETS {
        let Some(status) = usable.iter().find(|s| s.provider == preset.provider) else {
            continue;
        };
        if own.iter().any(|p| p.provider == preset.provider) {
            continue;
        }
        // The usual id may belong to a profile with another provider.
        for id in [preset.id, preset.provider.as_str()] {
            let model = status.default_model.as_deref();
            if store.attach_profile(preset.profile(id, model, node_id)).await? {
                changed = true;
                break;
            }
        }
    }

    let own = own_profiles(store, node_id).await?;
    let first = |usable_only: bool| {
        PRESETS
            .iter()
            .map(|preset| preset.provider)
            .filter(|provider| !usable_only || is_usable(*provider))
            .find_map(|provider| own.iter().find(|p| p.provider == provider))
    };
    if let Some(main) = first(true).or_else(|| first(false)) {
        changed |= store.set_missing_primary_ai(node_id, &main.id).await?;
    }
    Ok(Found { detected: usable.iter().map(|s| s.provider).collect(), changed })
}

/// Scans this machine and tells clients when something changed.
pub(crate) async fn run_and_announce(core: &Core) -> Result<DiscoveryResult> {
    run_and_announce_with(core, Prune::Now).await
}

/// Attaches newly detected AIs without dropping missing ones, and tells clients on change.
pub(crate) async fn attach_and_announce(core: &Core) -> Result<DiscoveryResult> {
    run_and_announce_with(core, Prune::Skip).await
}

async fn run_and_announce_with(core: &Core, prune: Prune) -> Result<DiscoveryResult> {
    let mut state = core.discovering.lock().await;
    let id = &core.local_node_id;
    let found = run_with(&core.store, core.providers.as_ref(), id, prune, Some(&mut state.missing))
        .await?;
    let node = core.store.node(id).await?;
    if found.changed {
        core.emit(ClientEvent::ProfilesUpdated { node_id: id.clone() });
        core.emit(ClientEvent::NodeStatus(node.clone()));
    }
    let profiles = own_profiles(&core.store, id).await?;
    Ok(DiscoveryResult { node, detected: found.detected, profiles })
}

/// Keeps looking for new AIs until the returned set is dropped.
pub(crate) fn spawn_watch(core: AppState) -> JoinSet<()> {
    let mut tasks = JoinSet::new();
    tasks.spawn(async move {
        // Not at once, as this machine was scanned when it started.
        let mut ticks = interval_at(Instant::now() + WATCH_INTERVAL, WATCH_INTERVAL);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            watch_once(&core).await;
        }
    });
    tasks
}

/// Scans this machine and copies what changed on the other nodes that are online.
pub(crate) async fn watch_once(core: &Core) {
    if let Err(error) = run_and_announce_with(core, Prune::AfterSecondMiss).await {
        tracing::warn!(%error, "cannot look for new AIs");
    }
    let nodes = match core.store.nodes().await {
        Ok(nodes) => nodes,
        Err(error) => return tracing::warn!(%error, "cannot list the nodes to sync"),
    };
    let online = nodes.into_iter().filter(|n| {
        n.id != core.local_node_id
            && n.mode != NodeMode::Offline
            && n.address.is_some()
            && n.has_api_token
    });
    join_all(online.map(|node| async move {
        let synced = async {
            match remote::of(core, &node.id).await? {
                Some(remote) => remote.sync_if_changed(core).await,
                None => Ok(false),
            }
        };
        if let Err(error) = synced.await {
            tracing::debug!(%error, node = node.id, "profile sync failed");
        }
    }))
    .await;
}
