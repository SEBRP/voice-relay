mod config;
mod server;
mod tui;

use std::path::PathBuf;

use tokio::sync::{mpsc, watch};

use multi_server_common::file_logger;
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

    let (tx, rx) = mpsc::unbounded_channel();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    if let Some(ref addr_str) = config.metrics.bind {
        let addr: std::net::SocketAddr = addr_str.parse().unwrap_or_else(|_| {
            eprintln!("Invalid metrics bind address: {addr_str}");
            std::process::exit(1);
        });
        metrics_exporter_prometheus::PrometheusBuilder::new()
            .with_http_listener(addr)
            .install()
            .expect("Failed to install Prometheus exporter");
    }

    tx.send(server::ServerEvent::Log(server::LogLevel::Info, format!(
        "voice-daemon v{}",
        env!("CARGO_PKG_VERSION"),
    )))
    .ok();

    let bind = config.relay.bind;
    let port = config.relay.port;
    let server_tx = tx.clone();
    let server_handle = tokio::spawn(async move {
        let server = RelayServer::new(bind, port, server_tx)
            .await
            .expect("Failed to bind UDP socket");
        server.run(shutdown_rx).await;
    });

    // Ctrl+C triggers graceful shutdown of the server task
    let signal_tx = tx.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            signal_tx.send(server::ServerEvent::Log(
                server::LogLevel::Info,
                "Ctrl+C received, shutting down...".to_string(),
            )).ok();
            let _ = shutdown_tx.send(true);
        }
    });

    let log_dir = PathBuf::from(&config.logging.log_dir);
    let file_logger = file_logger::spawn_file_logger(log_dir, None);

    let tui_result = tokio::task::spawn_blocking(move || {
        let terminal = ratatui::init();
        let result = Tui::new(rx, file_logger).run(terminal);
        ratatui::restore();
        result
    })
    .await
    .unwrap();

    // If TUI exits (user pressed q), also stop the server
    let _ = server_handle.abort();

    tui_result
}
