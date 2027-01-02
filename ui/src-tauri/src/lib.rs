//! Desktop shell. It finds or starts `kame-core` and tells the UI where it is;
//! everything else goes through the same HTTP/WebSocket API as other clients.

mod characters;
mod cli_sync;
mod finder;
mod macos;
mod overlay;
mod pointer;

use anyhow::{Context, Result};
use kame_core::RemoteMainHost;
use kame_protocol::{Health, Node, PairingInfo, DEFAULT_PORT};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    net::{IpAddr, Ipv4Addr},
    path::PathBuf,
    time::Duration,
};
use tokio::{net::TcpListener, sync::OnceCell};

const PROBE_TIMEOUT: Duration = Duration::from_secs(4);

/// What the UI talks to. With a Main Host on another machine that is the Main
/// Host, or the server of this machine for as long as the former is away.
#[derive(Clone, Serialize)]
struct Connection {
    url: String,
    token: String,
    local_url: String,
    local_token: String,
    remote_url: Option<String>,
    remote_token: Option<String>,
    hub_name: Option<String>,
    mode: Mode,
    #[serde(flatten)]
    machine: Machine,
}

/// How this computer is known. The id is the one its own server gave it, which
/// may be another one on the Main Host; the name and the address help there.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct Machine {
    local_node_id: Option<String>,
    local_node_name: Option<String>,
    /// Where other servers reach it.
    local_address: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    /// The server of this machine is the Main Host, or `KAME_SERVER` was set.
    Local,
    RemoteHub,
    StandaloneFallback,
}

/// The server that is always there.
#[derive(Clone)]
struct Local {
    url: String,
    token: String,
    /// Holds the choice of the Main Host; `None` when `KAME_SERVER` made it.
    data_dir: Option<PathBuf>,
}

/// Only the server of this machine is kept, as the Main Host may change.
#[derive(Default)]
struct Core(OnceCell<Local>);

/// Connects on the first call; a failure is reported and can be retried.
/// A frame of this machine's screen, for sharing it in a live call.
#[tauri::command]
async fn capture_screen_frame(max_height: Option<u32>) -> Result<kame_protocol::Screenshot, String> {
    kame_node::computer_use::capture_live_frame(max_height.unwrap_or(720))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn core_connection(
    app: tauri::AppHandle,
    core: tauri::State<'_, Core>,
) -> Result<Connection, String> {
    let start = || start_local(app);
    let local = core.0.get_or_try_init(start).await.map_err(|e| format!("{e:#}"))?;
    Ok(resolve(local).await)
}

/// Looks for the Main Host again. Never starts a second server.
#[tauri::command]
async fn resolve_connection(
    app: tauri::AppHandle,
    core: tauri::State<'_, Core>,
) -> Result<Connection, String> {
    core_connection(app, core).await
}

/// Finds or starts the server of this machine.
async fn start_local(app: tauri::AppHandle) -> Result<Local> {
    let data_dir = kame_node::paths::data_dir()?;
    let token =
        || kame_node::paths::read_token(&data_dir).context("no API token found; set KAME_TOKEN");

    // A Main Host on another machine, whatever the one here says.
    if let Ok(url) = std::env::var("KAME_SERVER") {
        let url = url.trim_end_matches('/').to_owned();
        return Ok(Local { url, token: token()?, data_dir: None });
    }

    // Asked first, as macOS lets two programs listen on the same port when one
    // uses all addresses and the other only the loopback address.
    let url = format!("http://127.0.0.1:{DEFAULT_PORT}");
    if is_kame_core(&url).await {
        return Ok(Local { url, token: token()?, data_dir: Some(data_dir) });
    }
    // For the same reason the loopback address is tried on its own, and let go.
    let is_free = TcpListener::bind((Ipv4Addr::LOCALHOST, DEFAULT_PORT)).await.is_ok();
    // On all addresses, so that paired servers can reach this one as well. They
    // need the API token.
    let port = if is_free { DEFAULT_PORT } else { 0 };
    let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
        Ok(listener) => listener,
        // Some other program has the port; any free one will do.
        Err(_) => TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?,
    };
    let url = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let core = kame_core::open_default(&data_dir).await?;
    core.set_app_updater(app_updater(app));
    tauri::async_runtime::spawn(async move {
        if let Err(error) = kame_core::serve(listener, core).await {
            eprintln!("kame-core stopped: {error:#}");
        }
    });
    Ok(Local { url, token: token()?, data_dir: Some(data_dir) })
}

/// Lets the update button of other servers update this app, which runs the
/// server of this machine.
fn app_updater(app: tauri::AppHandle) -> kame_core::AppUpdater {
    let restarting = app.clone();
    kame_core::AppUpdater {
        install: Box::new(move || {
            let app = app.clone();
            Box::pin(async move { install_update(&app).await.map_err(|e| format!("{e:#}")) })
        }),
        restart: Box::new(move || restarting.restart()),
    }
}

/// Returns the version it installed, if there was a newer one.
async fn install_update(app: &tauri::AppHandle) -> Result<Option<String>> {
    use tauri_plugin_updater::UpdaterExt;
    let Some(update) = app.updater()?.check().await? else { return Ok(None) };
    update.download_and_install(|_, _| {}, || {}).await?;
    Ok(Some(format!("v{}", update.version)))
}

async fn resolve(local: &Local) -> Connection {
    let hub = match &local.data_dir {
        // Asked first, as Windows may not let the database be read while the
        // server has it open. Older servers cannot tell.
        Some(data_dir) => match get(&local.url, &local.token, "/failover/main-host").await {
            Some(found) => found,
            None => kame_core::remote_main_host(data_dir).await.unwrap_or_else(|error| {
                // Such as a database of another version; this machine still works.
                eprintln!("cannot look up the Main Host: {error:#}");
                None
            }),
        },
        None => None,
    };
    let reachable = match &hub {
        Some(hub) => is_kame_core(&hub.url).await && accepts(&hub.url, &hub.token).await,
        None => false,
    };
    connection(local, hub, reachable, machine(local).await)
}

/// Empty when it cannot be told, as with a `KAME_SERVER` on another machine.
async fn machine(local: &Local) -> Machine {
    if local.data_dir.is_none() && !is_loopback(&local.url) {
        return Machine::default();
    }
    let (node, pairing) = tokio::join!(
        get::<Node>(&local.url, &local.token, "/node"),
        get::<PairingInfo>(&local.url, &local.token, "/pair"),
    );
    let Some(node) = node else { return Machine::default() };
    // Every machine has the same loopback address.
    let address =
        pairing.filter(|p| !p.loopback_only && !is_loopback(&format!("http://{}", p.host)));
    Machine {
        local_node_id: Some(node.id),
        local_node_name: Some(node.name),
        local_address: address.map(|p| p.host),
    }
}

fn is_loopback(url: &str) -> bool {
    let url = reqwest::Url::parse(url).ok();
    url.as_ref().and_then(|url| url.host_str()).is_some_and(|host| {
        let host = host.trim_matches(['[', ']']);
        host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    })
}

async fn get<T: DeserializeOwned>(url: &str, token: &str, path: &str) -> Option<T> {
    let request = reqwest::Client::new()
        .get(format!("{url}/api/v1{path}"))
        .bearer_auth(token)
        .timeout(PROBE_TIMEOUT);
    request.send().await.ok()?.error_for_status().ok()?.json().await.ok()
}

fn connection(
    local: &Local,
    hub: Option<RemoteMainHost>,
    reachable: bool,
    machine: Machine,
) -> Connection {
    let mode = match &hub {
        None => Mode::Local,
        Some(_) if reachable => Mode::RemoteHub,
        Some(_) => Mode::StandaloneFallback,
    };
    let (url, token) = match &hub {
        Some(hub) if reachable => (hub.url.clone(), hub.token.clone()),
        _ => (local.url.clone(), local.token.clone()),
    };
    let (hub_name, remote_url, remote_token) = match hub {
        Some(hub) => (Some(hub.name), Some(hub.url), Some(hub.token)),
        None => (None, None, None),
    };
    Connection {
        url,
        token,
        local_url: local.url.clone(),
        local_token: local.token.clone(),
        remote_url,
        remote_token,
        hub_name,
        mode,
        machine,
    }
}

/// The server takes our token, without which it is of no use.
async fn accepts(url: &str, token: &str) -> bool {
    let request = reqwest::Client::new()
        .get(format!("{url}/api/v1/node"))
        .bearer_auth(token)
        .timeout(PROBE_TIMEOUT);
    request.send().await.is_ok_and(|response| response.status().is_success())
}

async fn is_kame_core(url: &str) -> bool {
    let request = reqwest::Client::new().get(format!("{url}/api/v1/health")).timeout(PROBE_TIMEOUT);
    match request.send().await {
        Ok(response) => {
            response.json::<Health>().await.is_ok_and(|health| health.service == "kame-core")
        }
        Err(_) => false,
    }
}

pub fn run() {
    tauri::Builder::default()
        .register_uri_scheme_protocol("kamechar", |ctx, req| {
            characters::handle_scheme(ctx.app_handle(), &req)
        })
        .manage(Core::default())
        .manage(pointer::PointerState::default())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            overlay::setup(app.handle());
            cli_sync::spawn();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            characters::characters_list,
            characters::characters_import_image,
            characters::characters_create_live2d,
            characters::characters_write_file,
            characters::characters_finalize_live2d,
            characters::characters_delete,
            characters::characters_set_cubism_core,
            characters::characters_remove_cubism_core,
            core_connection,
            resolve_connection,
            capture_screen_frame,
            finder::reveal_in_finder,
            finder::save_download,
            finder::save_bytes,
            macos::macos_permissions,
            macos::open_macos_privacy,
            overlay::overlay_toggle,
            overlay::overlay_show,
            overlay::overlay_hide,
            overlay::overlay_cursor,
            overlay::overlay_click_through,
            overlay::overlay_set_expanded,
            overlay::overlay_set_layout,
            overlay::overlay_set_shortcut,
            overlay::mic_set_shortcut,
            overlay::live_call_set_shortcut,
            overlay::overlay_show_main,
            overlay::overlay_is_visible,
            pointer::pointer_show,
            pointer::pointer_take,
            pointer::pointer_status,
            pointer::pointer_notch_current,
            pointer::pointer_status_take
        ])
        .run(tauri::generate_context!())
        .expect("failed to start the desktop app");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_follows_the_main_host() {
        let local = Local { url: "http://l".into(), token: "lt".into(), data_dir: None };
        let machine = Machine { local_node_id: Some("mac".into()), ..Machine::default() };
        let hub = || {
            Some(RemoteMainHost { name: "nas".into(), url: "http://r".into(), token: "rt".into() })
        };
        for (hub, reachable, expected) in [
            (None, false, ("local", "http://l", "lt", None)),
            (hub(), true, ("remote_hub", "http://r", "rt", Some("http://r"))),
            (hub(), false, ("standalone_fallback", "http://l", "lt", Some("http://r"))),
        ] {
            let found = connection(&local, hub, reachable, machine.clone());
            let sent = serde_json::to_value(&found).unwrap();
            assert_eq!(sent["local_node_id"], "mac");
            let mode = serde_json::to_value(found.mode).unwrap();
            let remote_url = found.remote_url.as_deref();
            assert_eq!((mode.as_str().unwrap(), &*found.url, &*found.token, remote_url), expected);
            assert_eq!((&*found.local_url, &*found.local_token), ("http://l", "lt"));
        }
    }

    #[test]
    fn only_loopback_addresses_are_this_machine() {
        for url in ["http://127.0.0.1:7878", "http://localhost:1", "http://[::1]:7878"] {
            assert!(is_loopback(url), "{url}");
        }
        for url in ["http://100.64.0.9:7878", "http://homeserver:7878", "nonsense"] {
            assert!(!is_loopback(url), "{url}");
        }
    }
}
