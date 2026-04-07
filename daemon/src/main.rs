mod config;
mod server;
mod tui;

use std::io::IsTerminal;

use tokio::sync::{mpsc, watch};
use tracing::info;

use multi_server_common::log_buffer::LogBuffer;
use multi_server_common::metrics_init;
use multi_server_common::tracing_init;
use config::Config;
use server::RelayServer;
use tui::Tui;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let config_path = multi_server_common::config::resolve_config_path("config.toml");
    let config: Config = multi_server_common::config::load_config(&config_path)
        .unwrap_or_else(|e| {
            eprintln!("Failed to load config: {e}");
            std::process::exit(1);
        });

    let is_tty = std::io::stdout().is_terminal();
    let log_buffer = LogBuffer::new();
    tracing_init::init_tracing(
        is_tty,
        &log_buffer,
        std::path::Path::new("/var/voice-relay/logs"),
    );

    if let Some(ref addr_str) = config.metrics.bind {
        match metrics_init::init_prometheus(addr_str, |b| b) {
            Ok(addr) => info!("Prometheus metrics on http://{addr}/metrics"),
            Err(e) => {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
    }

    info!("voice-daemon v{}", env!("CARGO_PKG_VERSION"));

    let (tx, rx) = mpsc::unbounded_channel();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let bind = config.relay.bind;
    let port = config.relay.port;
    let server_handle = tokio::spawn(async move {
        let server = RelayServer::new(bind, port, tx)
            .await
            .expect("Failed to bind UDP socket");
        server.run(shutdown_rx).await;
    });

    // Ctrl+C triggers graceful shutdown of the server task
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            info!("Ctrl+C received, shutting down...");
            let _ = shutdown_tx.send(true);
        }
    });

    if is_tty {
        let tui_result = tokio::task::spawn_blocking(move || {
            let terminal = ratatui::init();
            let result = Tui::new(rx, log_buffer).run(terminal);
            ratatui::restore();
            result
        })
        .await
        .unwrap();

        server_handle.abort();
        tui_result
    } else {
        info!("No TTY detected — running in headless mode (logs only)");
        let _ = tokio::signal::ctrl_c().await;
        server_handle.abort();
        drop(rx);
        Ok(())
    }
}
