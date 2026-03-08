mod server;
mod tui;

use std::env;
use std::net::IpAddr;
use std::path::PathBuf;

use tokio::sync::{mpsc, watch};

use multi_server_common::file_logger;
use server::RelayServer;
use tui::Tui;

fn parse_args() -> (IpAddr, u16, Option<String>) {
    let mut bind: IpAddr = [0, 0, 0, 0].into();
    let mut port: u16 = 4000;
    let mut metrics_bind: Option<String> = None;

    let args: Vec<String> = env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                i += 1;
                if let Some(val) = args.get(i) {
                    bind = val.parse().unwrap_or_else(|_| {
                        eprintln!("Invalid bind address: {val}");
                        std::process::exit(1);
                    });
                } else {
                    eprintln!("--bind requires an address");
                    std::process::exit(1);
                }
            }
            "--metrics" => {
                i += 1;
                if let Some(val) = args.get(i) {
                    metrics_bind = Some(val.clone());
                } else {
                    eprintln!("--metrics requires an address (e.g. 0.0.0.0:9100)");
                    std::process::exit(1);
                }
            }
            other => {
                port = other.parse().unwrap_or_else(|_| {
                    eprintln!("Invalid port: {other}");
                    std::process::exit(1);
                });
            }
        }
        i += 1;
    }

    (bind, port, metrics_bind)
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let (bind, port, metrics_bind) = parse_args();

    let (tx, rx) = mpsc::unbounded_channel();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    if let Some(ref addr_str) = metrics_bind {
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

    let log_dir = PathBuf::from(env::var("VOICE_RELAY_LOG_DIR").unwrap_or_else(|_| "/var/log/voice-daemon".to_string()));
    let file_logger = file_logger::spawn_file_logger(log_dir);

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
