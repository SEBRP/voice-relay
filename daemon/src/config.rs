use std::net::IpAddr;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub relay: RelayConfig,
    #[serde(default)]
    pub metrics: MetricsConfig,
    #[serde(default)]
    pub logging: LoggingConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RelayConfig {
    /// Address the UDP relay socket binds to.
    #[serde(default = "default_bind")]
    pub bind: IpAddr,
    /// UDP port for voice relay traffic.
    #[serde(default = "default_port")]
    pub port: u16,
}

fn default_bind() -> IpAddr {
    [0, 0, 0, 0].into()
}

fn default_port() -> u16 {
    4000
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MetricsConfig {
    /// Optional Prometheus metrics endpoint (e.g. "0.0.0.0:9100").
    pub bind: Option<String>,
}

pub use multi_server_common::config::LoggingConfig;
