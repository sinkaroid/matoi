#![recursion_limit = "512"]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::string_slice,
        clippy::clone_on_ref_ptr
    )
)]

mod cache;
mod config;
mod error;
mod graphql;
mod handlers;
mod metrics;
mod middleware;
mod models;
mod providers;
mod proxy;
mod router;
mod service;
mod state;

use std::net::{IpAddr, SocketAddr};
use std::process::ExitCode;

use tokio::net::TcpListener;
use tokio::signal;

use crate::config::{APP_VERSION, Config};
use crate::router::build_router;
use crate::state::AppState;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args
        .iter()
        .any(|a| a == "--version" || a == "-version" || a == "-V")
    {
        println!("sinkaroid/matoi v{APP_VERSION}");
        return ExitCode::SUCCESS;
    }

    let cfg = match Config::load() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("Failed to load configuration: {err}");
            return ExitCode::FAILURE;
        }
    };

    if cfg.enable_logs {
        let filter =
            std::env::var("RUST_LOG").unwrap_or_else(|_| "info,tower_http=info".to_owned());
        if let Err(err) = tracing_subscriber::fmt().with_env_filter(filter).try_init() {
            eprintln!("Tracing subscriber initialization skipped: {err}");
        }
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("Failed to build Tokio runtime: {err}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = runtime.block_on(run_server(cfg)) {
        eprintln!("{err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

async fn run_server(cfg: Config) -> Result<(), String> {
    let state = AppState::new(cfg.clone())
        .await
        .map_err(|err| format!("Failed to initialize application state: {err}"))?;

    state.metrics.spawn_collector(cfg.malloc_trim);
    state.cache.spawn_keepalive();

    let ip: IpAddr = cfg.host.parse().unwrap_or(IpAddr::from([0, 0, 0, 0]));
    let addr = SocketAddr::from((ip, cfg.port));
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|err| format!("Failed to bind {addr}: {err}"))?;

    tracing::info!("Starting server on {addr}");
    let app = build_router(state);

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|err| format!("Server error: {err}"))
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = signal::ctrl_c().await {
            tracing::warn!("Ctrl-C signal handler failed: {err}");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = signal::unix::signal(signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
