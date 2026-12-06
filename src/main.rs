#![recursion_limit = "512"]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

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
use std::process;

use tokio::net::TcpListener;
use tokio::signal;

use crate::config::{APP_VERSION, Config};
use crate::router::build_router;
use crate::state::AppState;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args
        .iter()
        .any(|a| a == "--version" || a == "-version" || a == "-V")
    {
        println!("sinkaroid/matoi v{APP_VERSION}");
        return;
    }

    let cfg = Config::load();

    if cfg.enable_logs {
        let filter =
            std::env::var("RUST_LOG").unwrap_or_else(|_| "info,tower_http=info".to_owned());
        let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
    }

    let state = match AppState::new(cfg.clone()).await {
        Ok(st) => st,
        Err(err) => {
            eprintln!("Failed to initialize application state: {err}");
            process::exit(1);
        }
    };

    if cfg.malloc_trim {
        spawn_opt_in_malloc_trim();
    }
    spawn_eventloop_lag_monitor(state.metrics.clone());

    let ip: IpAddr = cfg.host.parse().unwrap_or(IpAddr::from([0, 0, 0, 0]));
    let addr = SocketAddr::from((ip, cfg.port));
    let listener = match TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("Failed to bind {addr}: {err}");
            process::exit(1);
        }
    };

    tracing::info!("Starting server on {addr}");
    let app = build_router(state);

    if let Err(err) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        eprintln!("Server error: {err}");
        process::exit(1);
    }
}

fn spawn_opt_in_malloc_trim() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        tokio::spawn(async {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
            loop {
                interval.tick().await;
                let _ = tokio::task::spawn_blocking(|| unsafe {
                    libc::malloc_trim(0);
                })
                .await;
            }
        });
    }
}

fn spawn_eventloop_lag_monitor(metrics: std::sync::Arc<crate::metrics::Metrics>) {
    tokio::spawn(async move {
        let period = std::time::Duration::from_secs(1);
        let mut expected = tokio::time::Instant::now() + period;
        loop {
            tokio::time::sleep_until(expected).await;
            let now = tokio::time::Instant::now();
            let lag = now.saturating_duration_since(expected);
            metrics.set_eventloop_lag_nanos(u64::try_from(lag.as_nanos()).unwrap_or(u64::MAX));
            expected = now + period;
        }
    });
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = signal::ctrl_c().await;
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
