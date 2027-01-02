//! Finding nodes, projects and AIs by what the user calls them.

use crate::{
    error::{AppError, Result as CoreResult},
    voice_live::{
        catalog::{ASK_NODE, LIVE_FILE, SPAWN_WORKER},
        dialect::ToolCall,
        LiveContext,
    },
    Core,
};
use kame_protocol::{AiProfile, Node, Project};

/// The node an action is for: the one named -> the device the user is on -> the one open in
/// the UI -> the main host.
pub(in crate::voice_live) fn computer_node<'a>(
    nodes: &'a [Node],
    ctx: &LiveContext,
    name: Option<&str>,
) -> CoreResult<&'a Node> {
    if let Some(name) = name {
        return find_node(nodes, name);
    }
    default_node(nodes, ctx)
        .ok_or_else(|| AppError::bad_request("no node is available for computer tasks"))
}

/// Where a request goes when no node was named.
pub(in crate::voice_live) fn default_node<'a>(
    nodes: &'a [Node],
    ctx: &LiveContext,
) -> Option<&'a Node> {
    let known =
        |id: &Option<String>| id.as_deref().and_then(|id| nodes.iter().find(|n| n.id == id));
    known(&ctx.device_node_id)
        .or_else(|| known(&ctx.active_node_id))
        .or_else(|| nodes.iter().find(|n| n.is_main_host))
        .or_else(|| nodes.first())
}

pub(in crate::voice_live) fn resolve_computer_use_ai(
    profiles: &[AiProfile],
    node: &Node,
    project: Option<&Project>,
    preferred: Option<&str>,
) -> Option<String> {
    if let Some(wanted) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        let key = plain_key(wanted);
        let on_node = |p: &&AiProfile| runs_on(p, node);
        let matches = |p: &&AiProfile| {
            p.id == wanted
                || p.name == wanted
                || plain_key(&p.name) == key
                || plain_key(p.provider.as_str()) == key
        };
        if let Some(found) =
            profiles.iter().filter(on_node).find(matches).or_else(|| profiles.iter().find(matches))
        {
            return Some(found.id.clone());
        }
        // Chosen on another server, where the id has the node in front or not.
        let bare = |id: &str| id.rsplit(':').next() == wanted.rsplit(':').next();
        if let Some(found) = profiles.iter().filter(on_node).find(|p| bare(&p.id)) {
            return Some(found.id.clone());
        }
    }
    project
        .and_then(|p| p.default_ai_profile_id.clone())
        .or_else(|| node.primary_ai_profile_id.clone())
}

pub(crate) fn plain_key(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The item with this id or name, or else the only one with such a name. Names
/// are heard, not typed, so case, spaces and punctuation do not matter.
fn named<'a, T>(items: &[&'a T], names: fn(&T) -> [&str; 2], wanted: &str) -> Option<&'a T> {
    let key = plain_key(wanted);
    let similar = |test: &dyn Fn(&str) -> bool| {
        let mut found = items
            .iter()
            .copied()
            .filter(|item| names(item).iter().any(|name| test(&plain_key(name))));
        // Never a guess between several.
        found.next().filter(|_| found.next().is_none())
    };
    let exact = items.iter().copied().find(|item| names(item).contains(&wanted));
    exact
        .or_else(|| similar(&|name| name == key))
        .or_else(|| similar(&|name| !key.is_empty() && name.contains(&key)))
}

pub(in crate::voice_live) fn find_node<'a>(
    nodes: &'a [Node],
    wanted: &str,
) -> CoreResult<&'a Node> {
    let all: Vec<_> = nodes.iter().collect();
    named(&all, |n| [&n.id, &n.name], wanted).ok_or_else(|| {
        let names: Vec<_> = nodes.iter().map(|n| n.name.as_str()).collect();
        let names = names.join(", ");
        AppError::bad_request(format!("no single node matches `{wanted}`; there are: {names}"))
    })
}

/// Words that say nothing about which project is meant.
const GENERIC_WORDS: [&str; 6] = ["project", "app", "game", "프로젝트", "앱", "게임"];

/// The words of a name that can tell it from others.
fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| word.chars().count() > 1 && !word.chars().all(char::is_numeric))
        .filter(|word| !GENERIC_WORDS.contains(&word.as_str()))
        .collect()
}

/// Whether two words are the same or one is part of the other (`cycle`, `bicycle`).
/// Short ones are in too many others, though a syllable of Hangul says more than a letter.
fn related(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let enough = if short.is_ascii() { 4 } else { 2 };
    short == long || (short.chars().count() >= enough && long.contains(short))
}

/// The one project that shares the most words with what was said; never a guess between
/// several. Copies on other nodes have the same name, so there the node decides.
fn similar_project<'a>(
    projects: &'a [Project],
    node_id: Option<&str>,
    wanted: &str,
) -> Option<&'a Project> {
    let wanted = words(wanted);
    let score = |project: &Project| {
        let name = words(&project.name);
        wanted.iter().filter(|word| name.iter().any(|other| related(word, other))).count()
    };
    let best = projects.iter().map(score).max().filter(|best| *best > 0)?;
    let found: Vec<_> = projects.iter().filter(|p| score(p) == best).collect();
    if let [only] = found[..] {
        return Some(only);
    }
    if found.iter().any(|p| plain_key(&p.name) != plain_key(&found[0].name)) {
        return None;
    }
    found.into_iter().find(|p| Some(p.node_id.as_str()) == node_id)
}

/// Finds a project by spoken name or ID, preferring projects on `node_id` first.
pub(in crate::voice_live) fn find_project<'a>(
    projects: &'a [Project],
    node_id: Option<&str>,
    wanted: &str,
) -> CoreResult<&'a Project> {
    let find = |list: &[&'a Project]| named(list, |p| [&p.id, &p.name], wanted);
    if let Some(node_id) = node_id {
        let on_node: Vec<_> = projects.iter().filter(|p| p.node_id == node_id).collect();
        if let Some(found) = find(&on_node) {
            return Ok(found);
        }
    }
    let all: Vec<_> = projects.iter().collect();
    find(&all).or_else(|| similar_project(projects, node_id, wanted)).ok_or_else(|| {
        let names: Vec<_> = projects.iter().map(|p| p.name.as_str()).collect();
        let names = names.join(", ");
        AppError::bad_request(format!("no single project matches `{wanted}`; there are: {names}"))
    })
}

/// The name of the project that a tool is about to send a request to, for the user.
pub(in crate::voice_live) async fn request_target(
    core: &Core,
    ctx: &LiveContext,
    call: &ToolCall,
) -> Option<String> {
    let wanted = match call.name.as_str() {
        ASK_NODE | SPAWN_WORKER => call.optional("project"),
        LIVE_FILE if call.optional("action")?.eq_ignore_ascii_case("dispatch") => {
            call.optional("project").or_else(|| ctx.active_project_id.clone())
        }
        _ => None,
    }?;
    let (nodes, projects) = (core.store.nodes().await.ok()?, core.store.projects().await.ok()?);
    let node = match call.optional("node") {
        None if call.name != ASK_NODE => None,
        named => computer_node(&nodes, ctx, named.as_deref()).ok(),
    };
    let found = find_project(&projects, node.map(|n| n.id.as_str()), &wanted);
    Some(found.map_or(wanted, |project| project.name.clone()))
}

/// Profiles without a node run on the Main Host.
pub(in crate::voice_live) fn runs_on(profile: &AiProfile, node: &Node) -> bool {
    profile.default_node_id.as_ref().map_or(node.is_main_host, |id| *id == node.id)
}
