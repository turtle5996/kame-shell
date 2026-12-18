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
    let listener = tokio::net::TcpListener::bind(args.bind)
        .await
        .with_context(|| format!("cannot listen on {}", args.bind))?;
    let core = kame_core::open_default(&data_dir).await?;
    tracing::info!(data_dir = %data_dir.display(), "API token is in the `token` file there");
    tokio::select! {
        result = kame_core::serve(listener, core) => result,
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}
