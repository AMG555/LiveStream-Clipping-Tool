#![allow(dead_code)]

//! Prometheus metrics HTTP server on :9998.
//!
//! Exposes metrics for the monitoring stack to scrape.
//! Runs on an internal port — never exposed to the internet.

use axum::{routing::get, Router};
use prometheus::{Gauge, Opts, Registry, TextEncoder};
use std::sync::Arc;
use tracing::info;

/// Metrics server state shared between the HTTP handler and the heartbeat loop.
#[derive(Clone)]
pub struct Metrics {
    pub active_streams:   Gauge,
    pub cpu_percent:      Gauge,
    pub memory_percent:   Gauge,
    pub disk_used_bytes:  Gauge,
    pub network_in_bps:   Gauge,
    pub network_out_bps:  Gauge,
    registry:             Arc<Registry>,
}

impl Metrics {
    pub fn new() -> anyhow::Result<Self> {
        let registry = Registry::new();

        let active_streams = Gauge::with_opts(
            Opts::new("ct_media_node_active_streams", "Number of active streams on this node")
        )?;
        let cpu_percent = Gauge::with_opts(
            Opts::new("ct_media_node_cpu_percent", "CPU usage percent")
        )?;
        let memory_percent = Gauge::with_opts(
            Opts::new("ct_media_node_memory_percent", "Memory usage percent")
        )?;
        let disk_used_bytes = Gauge::with_opts(
            Opts::new("ct_media_node_disk_used_bytes", "Disk used bytes")
        )?;
        let network_in_bps = Gauge::with_opts(
            Opts::new("ct_media_node_network_in_bps", "Network inbound bytes/sec")
        )?;
        let network_out_bps = Gauge::with_opts(
            Opts::new("ct_media_node_network_out_bps", "Network outbound bytes/sec")
        )?;

        registry.register(Box::new(active_streams.clone()))?;
        registry.register(Box::new(cpu_percent.clone()))?;
        registry.register(Box::new(memory_percent.clone()))?;
        registry.register(Box::new(disk_used_bytes.clone()))?;
        registry.register(Box::new(network_in_bps.clone()))?;
        registry.register(Box::new(network_out_bps.clone()))?;

        Ok(Self {
            active_streams,
            cpu_percent,
            memory_percent,
            disk_used_bytes,
            network_in_bps,
            network_out_bps,
            registry: Arc::new(registry),
        })
    }

    /// Render metrics in Prometheus text format.
    pub fn render(&self) -> String {
        let encoder = TextEncoder::new();
        let mf = self.registry.gather();
        encoder.encode_to_string(&mf).unwrap_or_default()
    }
}

/// Start the Prometheus metrics HTTP server.
pub async fn serve(port: u16) {
    let metrics = Metrics::new().expect("failed to initialize Prometheus metrics");
    let metrics = Arc::new(metrics);
    let metrics_clone = Arc::clone(&metrics);

    let app = Router::new()
        .route("/metrics", get(move || {
            let m = Arc::clone(&metrics_clone);
            async move {
                axum::response::Response::builder()
                    .header("Content-Type", "text/plain; version=0.0.4")
                    .body(axum::body::Body::from(m.render()))
                    .unwrap()
            }
        }))
        .route("/health", get(|| async { "ok" }));

    let addr: std::net::SocketAddr = format!("0.0.0.0:{}", port).parse().unwrap();
    info!(%addr, "metrics server starting");

    let listener = tokio::net::TcpListener::bind(addr).await
        .expect("failed to bind metrics server port");

    axum::serve(listener, app).await
        .expect("metrics server crashed");
}
