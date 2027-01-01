//! Finding nodes, projects and AIs by what the user calls them.

use crate::{
    error::{AppError, Result as CoreResult},
    voice_live::LiveContext,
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
pub(in crate::voice_live) fn default_node<'a>(nodes: &'a [Node], ctx: &LiveContext) -> Option<&'a Node> {
    let known = |id: &Option<String>| {
        id.as_deref().and_then(|id| nodes.iter().find(|n| n.id == id))
    };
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
        let on_node = |p: &&AiProfile| {
            p.default_node_id.as_ref().map_or(node.is_main_host, |id| id == &node.id)
        };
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

/// Names are heard, not typed, so case, spaces and punctuation do not matter.
pub(in crate::voice_live) fn find_node<'a>(nodes: &'a [Node], wanted: &str) -> CoreResult<&'a Node> {
    let exact = nodes.iter().find(|n| n.id == wanted || n.name == wanted);
    let key = plain_key(wanted);
    let similar = |test: &dyn Fn(&str) -> bool| {
        let mut found = nodes.iter().filter(|n| test(&plain_key(&n.name)) || test(&plain_key(&n.id)));
        // Never a guess between several machines.
        found.next().filter(|_| found.next().is_none())
    };
    exact
        .or_else(|| similar(&|name| name == key))
        .or_else(|| similar(&|name| !key.is_empty() && name.contains(&key)))
        .ok_or_else(|| {
            let names: Vec<_> = nodes.iter().map(|n| n.name.as_str()).collect();
            let names = names.join(", ");
            AppError::bad_request(format!("no single node matches `{wanted}`; there are: {names}"))
        })
}

/// Finds a project by spoken name or ID, preferring projects on `node_id` first.
pub(in crate::voice_live) fn find_project<'a>(
    projects: &'a [Project],
    node_id: Option<&str>,
    wanted: &str,
) -> CoreResult<&'a Project> {
    let key = plain_key(wanted);
    let match_in = |list: &[&'a Project]| -> Option<&'a Project> {
        let exact = list.iter().copied().find(|p| p.id == wanted || p.name == wanted);
        let similar = |test: &dyn Fn(&str) -> bool| {
            let mut found =
                list.iter().copied().filter(|p| test(&plain_key(&p.name)) || test(&plain_key(&p.id)));
            found.next().filter(|_| found.next().is_none())
        };
        exact
            .or_else(|| similar(&|name| name == key))
            .or_else(|| similar(&|name| !key.is_empty() && name.contains(&key)))
    };
    if let Some(node_id) = node_id {
        let on_node: Vec<_> = projects.iter().filter(|p| p.node_id == node_id).collect();
        if let Some(found) = match_in(&on_node) {
            return Ok(found);
        }
    }
    let all: Vec<_> = projects.iter().collect();
    match_in(&all).ok_or_else(|| {
        let names: Vec<_> = projects.iter().map(|p| p.name.as_str()).collect();
        let names = names.join(", ");
        AppError::bad_request(format!("no single project matches `{wanted}`; there are: {names}"))
    })
}
