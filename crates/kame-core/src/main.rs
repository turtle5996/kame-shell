use anyhow::{Context, Result};
use clap::Parser;
use std::{net::SocketAddr, path::PathBuf};

/// kame-shell Main Host server.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Address to listen on. Use a private-network address to reach it from other devices.
    #[arg(long, env = "KAME_BIND", default_value_t = SocketAddr::from(([127, 0, 0, 1], kame_protocol::DEFAULT_PORT)))]
    bind: SocketAddr,
    /// Where the database, API token and profiles live.
    #[arg(long, env = "KAME_DATA_DIR")]
    data_dir: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,sqlx=warn".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let args = Args::parse();
    let data_dir = match args.data_dir {
        Some(dir) => dir,
        None => kame_node::paths::data_dir()?,
    };
    // Bind first, so a second instance fails before touching the database.
    let listener =
        listen(args.bind).await.with_context(|| format!("cannot listen on {}", args.bind))?;
    let loopback = loopback_too(args.bind).await;
    let core = kame_core::open_default(&data_dir).await?;
    tracing::info!(data_dir = %data_dir.display(), "API token is in the `token` file there");
    tokio::select! {
        result = kame_core::serve_also(listener, loopback, core) => result,
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}

/// The loopback address, too, when only a network address was given, so that
/// the app on this machine finds this server instead of starting its own.
async fn loopback_too(bind: SocketAddr) -> Option<tokio::net::TcpListener> {
    let ip = bind.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        return None;
    }
    let local: std::net::IpAddr = if ip.is_ipv4() {
        std::net::Ipv4Addr::LOCALHOST.into()
    } else {
        std::net::Ipv6Addr::LOCALHOST.into()
    };
    match listen(SocketAddr::new(local, bind.port())).await {
        Ok(listener) => Some(listener),
        Err(error) => {
            tracing::warn!(%error, "cannot listen on the loopback address as well");
            None
        }
    }
}

/// After an update, the server that started this one may still be letting go
/// of the port.
async fn listen(address: SocketAddr) -> std::io::Result<tokio::net::TcpListener> {
    let restarted = std::env::var_os("KAME_RESTARTED").is_some();
    let mut tries = if restarted { 60 } else { 1 };
    loop {
        match tokio::net::TcpListener::bind(address).await {
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && tries > 1 => {
                tries -= 1;
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            result => return result,
        }
    }
}
