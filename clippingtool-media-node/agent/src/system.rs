#![allow(dead_code, unused_imports)]

//! System metrics collection: CPU, memory, disk, network.
//!
//! Uses /proc filesystem (Linux-specific) for low-overhead polling.
//! Falls back gracefully on non-Linux platforms (dev/test environments).

use anyhow::Result;

/// System metrics snapshot.
#[derive(Debug, Clone, Default)]
pub struct SystemMetrics {
    pub cpu_percent:      f64,
    pub memory_percent:   f64,
    pub memory_used_mb:   u64,
    pub disk_used_bytes:  u64,
    pub disk_total_bytes: u64,
    pub network_in_bps:   u64,
    pub network_out_bps:  u64,
}

/// Collect current system metrics.
pub async fn collect() -> SystemMetrics {
    #[cfg(target_os = "linux")]
    {
        collect_linux().await.unwrap_or_default()
    }
    #[cfg(not(target_os = "linux"))]
    {
        // Dev/test environment — return dummy metrics
        SystemMetrics {
            cpu_percent:    10.0,
            memory_percent: 30.0,
            memory_used_mb: 4096,
            ..Default::default()
        }
    }
}

#[cfg(target_os = "linux")]
async fn collect_linux() -> Result<SystemMetrics> {
    // ── CPU ───────────────────────────────────────────────────────────────────
    let cpu_percent = read_cpu_percent().await.unwrap_or(0.0);

    // ── Memory ────────────────────────────────────────────────────────────────
    let (memory_used_mb, memory_percent) = read_memory().await.unwrap_or((0, 0.0));

    // ── Disk ──────────────────────────────────────────────────────────────────
    let (disk_used_bytes, disk_total_bytes) = read_disk("/").await.unwrap_or((0, 0));

    // ── Network ───────────────────────────────────────────────────────────────
    let (network_in_bps, network_out_bps) = read_network().await.unwrap_or((0, 0));

    Ok(SystemMetrics {
        cpu_percent,
        memory_percent,
        memory_used_mb,
        disk_used_bytes,
        disk_total_bytes,
        network_in_bps,
        network_out_bps,
    })
}

#[cfg(target_os = "linux")]
async fn read_cpu_percent() -> Result<f64> {
    // Read /proc/stat twice with a 100ms interval, calculate delta
    let sample1 = read_proc_stat_cpu().await?;
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
    let sample2 = read_proc_stat_cpu().await?;

    let total_delta = (sample2.total - sample1.total) as f64;
    let idle_delta  = (sample2.idle  - sample1.idle)  as f64;

    if total_delta == 0.0 {
        return Ok(0.0);
    }

    Ok((1.0 - idle_delta / total_delta) * 100.0)
}

#[cfg(target_os = "linux")]
struct CpuSample { total: u64, idle: u64 }

#[cfg(target_os = "linux")]
async fn read_proc_stat_cpu() -> Result<CpuSample> {
    use tokio::io::AsyncBufReadExt;
    let file = tokio::fs::File::open("/proc/stat").await?;
    let mut reader = tokio::io::BufReader::new(file);
    let mut line = String::new();
    reader.read_line(&mut line).await?;

    // cpu  user nice system idle iowait irq softirq steal guest guest_nice
    let fields: Vec<u64> = line
        .split_whitespace()
        .skip(1) // skip "cpu"
        .filter_map(|s| s.parse().ok())
        .collect();

    if fields.len() < 4 {
        anyhow::bail!("unexpected /proc/stat format");
    }

    let idle  = fields[3];
    let total = fields.iter().sum();
    Ok(CpuSample { total, idle })
}

#[cfg(target_os = "linux")]
async fn read_memory() -> Result<(u64, f64)> {
    use tokio::io::AsyncBufReadExt;
    let file = tokio::fs::File::open("/proc/meminfo").await?;
    let reader = tokio::io::BufReader::new(file);
    let mut lines = reader.lines();

    let mut mem_total: u64 = 0;
    let mut mem_available: u64 = 0;

    while let Some(line) = lines.next_line().await? {
        if line.starts_with("MemTotal:") {
            mem_total = parse_meminfo_kb(&line);
        } else if line.starts_with("MemAvailable:") {
            mem_available = parse_meminfo_kb(&line);
            break;
        }
    }

    if mem_total == 0 {
        return Ok((0, 0.0));
    }

    let used_kb     = mem_total.saturating_sub(mem_available);
    let used_mb     = used_kb / 1024;
    let percent     = (used_kb as f64 / mem_total as f64) * 100.0;

    Ok((used_mb, percent))
}

#[cfg(target_os = "linux")]
fn parse_meminfo_kb(line: &str) -> u64 {
    line.split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
async fn read_disk(mount_point: &str) -> Result<(u64, u64)> {
    use std::ffi::CString;
    // Use statvfs via libc
    let path = CString::new(mount_point)?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let ret = unsafe { libc::statvfs(path.as_ptr(), &mut stat) };
    if ret != 0 {
        anyhow::bail!("statvfs failed");
    }
    let total = stat.f_blocks * stat.f_frsize;
    let free  = stat.f_bfree  * stat.f_frsize;
    let used  = total.saturating_sub(free);
    Ok((used, total))
}

#[cfg(target_os = "linux")]
async fn read_network() -> Result<(u64, u64)> {
    // Read /proc/net/dev twice, compute byte-per-second delta
    let (rx1, tx1) = read_net_bytes().await?;
    tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
    let (rx2, tx2) = read_net_bytes().await?;
    Ok((rx2.saturating_sub(rx1), tx2.saturating_sub(tx1)))
}

#[cfg(target_os = "linux")]
async fn read_net_bytes() -> Result<(u64, u64)> {
    use tokio::io::AsyncBufReadExt;
    let file = tokio::fs::File::open("/proc/net/dev").await?;
    let reader = tokio::io::BufReader::new(file);
    let mut lines = reader.lines();

    let mut total_rx: u64 = 0;
    let mut total_tx: u64 = 0;

    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        // Skip header lines
        if line.starts_with("Inter") || line.starts_with("face") || line.is_empty() {
            continue;
        }
        // Skip loopback
        if line.starts_with("lo:") {
            continue;
        }
        // Format: iface: rx_bytes rx_packets ... tx_bytes tx_packets ...
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 10 {
            let rx: u64 = parts[1].parse().unwrap_or(0);
            let tx: u64 = parts[9].parse().unwrap_or(0);
            total_rx += rx;
            total_tx += tx;
        }
    }

    Ok((total_rx, total_tx))
}
