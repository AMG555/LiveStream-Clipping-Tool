//! Placement scheduler: selects the optimal media node for a new stream.
//!
//! # Algorithm
//!
//! 1. Filter to nodes that are ACTIVE with a recent heartbeat (< 60s stale).
//! 2. Filter to nodes with available stream slots (active_streams < capacity × 0.70).
//! 3. Filter to nodes matching required provider type (if specified — hard filter).
//! 4. Filter to nodes in preferred region — SOFT filter: if no eligible nodes exist
//!    in the preferred region, falls back to any available region.
//! 5. Score all eligible candidates by a composite metric:
//!
//! ```text
//!    score = slot_score + cpu_score + network_score + disk_score + geo_score
//!
//!    slot_score:    (capacity - active) / capacity          × 35   (35 pts max)
//!    cpu_score:     (1 - cpu_pct/100)                       × 20   (20 pts max)
//!    network_score: (1 - net_in_bps / 1Gbps)                × 20   (20 pts max)
//!    disk_score:    (1 - disk_used / 2TB)                   × 10   (10 pts max)
//!    geo_score:     proximity(broadcaster, node)            × 15   (15 pts max)
//! ```
//!
//! 6. Return the highest-scoring candidate.
//!
//! # Why geo is NOT the only dimension
//!
//! A broadcaster in Mumbai should NOT always go to the closest Mumbai node if
//! that node is running at 85% CPU. A slightly more distant Singapore node at
//! 20% CPU will provide a better experience. The 5-dimension composite ensures
//! the system prefers near + healthy nodes over either pure proximity or pure
//! capacity.
//!
//! # Geo scoring
//!
//! When `broadcaster_country` is provided, the scheduler checks `latency_profile`
//! first (operator-measured P50 RTT). If no latency data is available, it falls
//! back to haversine distance from node coordinates. If node coordinates are
//! also missing, geo_score defaults to 7.5 (neutral, half of 15 pts).
//!
//! # Capacity safety margin
//! We schedule up to 70% of declared stream capacity, never 100%.
//!
//! # No stream migration
//! The scheduler only places *new* streams. Existing streams are NEVER moved
//! to rebalance load — this is the core operational promise of the architecture.

use anyhow::{anyhow, Result};
use chrono::{Duration, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::media_orchestrator::providers::ProviderType;

/// Safety margin: never schedule beyond this fraction of declared stream capacity.
const CAPACITY_SAFETY_MARGIN: f64 = 0.70;

/// Reference ceiling for network scoring: 1 Gbps in bytes/sec.
const MAX_NETWORK_IN_BPS: f64 = 125_000_000.0;

/// Reference ceiling for disk scoring: 2 TB in bytes.
const MAX_DISK_BYTES: f64 = 2_000_000_000_000.0;

/// Geo score when no distance data is available (neutral = 7.5 / 15 = 50%).
const GEO_SCORE_NEUTRAL: f64 = 7.5;

/// Reference "far away" latency ceiling in ms. Nodes above this get 0 geo pts.
const GEO_MAX_LATENCY_MS: f64 = 300.0;

/// Earth's mean radius in km (for haversine distance).
const EARTH_RADIUS_KM: f64 = 6371.0;

// ── Score weights ─────────────────────────────────────────────────────────────
const W_SLOT:    f64 = 35.0;
const W_CPU:     f64 = 20.0;
const W_NETWORK: f64 = 20.0;
const W_DISK:    f64 = 10.0;
const W_GEO:     f64 = 15.0;

/// A candidate node returned by the scheduler, with pre-computed placement score.
#[derive(Debug, Clone)]
pub struct CandidateNode {
    pub id:               Uuid,
    pub name:             String,
    pub region:           String,
    pub country:          Option<String>,
    pub city:             Option<String>,
    pub provider_type:    ProviderType,
    pub api_base_url:     String,
    /// Public-facing hostname for RTMP/HLS/SRT URLs (e.g. "localhost", "192.168.1.10").
    /// This is `media_nodes.hostname`, NOT parsed from api_base_url (which is a Docker
    /// internal hostname like "mediamtx"). Always use this for ingest/playback URLs.
    pub hostname:         String,
    pub api_token_hash:   Option<String>,
    pub rtmp_port:        i32,
    pub hls_port:         i32,
    pub srt_port:         Option<i32>,
    pub processing_region: Option<String>,
    /// How many more streams this node can accept (after safety margin).
    pub available_slots:  i32,
    pub cpu_percent:      Option<f64>,
    /// Composite placement score (higher = better).
    /// slot(35) + cpu(20) + network(20) + disk(10) + geo(15) = 100 pts max.
    pub placement_score:  f64,
}

/// Placement request parameters.
#[derive(Debug, Default)]
pub struct PlacementRequest {
    /// Prefer a node in this region. Soft filter — if no nodes exist in this
    /// region, the scheduler falls back to any available region.
    pub preferred_region: Option<String>,
    /// Require a specific provider type. Hard filter — `None` = any provider.
    pub required_provider: Option<ProviderType>,
    /// Broadcaster's approximate country (ISO 3166-1 alpha-2).
    /// Sourced from Cloudflare's `CF-IPCountry` header at stream creation time.
    /// Used for geo proximity scoring. None = neutral geo score.
    pub broadcaster_country: Option<String>,
    /// Broadcaster's coordinates if available (from IP geolocation service).
    /// Takes precedence over country-based lookup for distance calculation.
    pub broadcaster_lat: Option<f64>,
    pub broadcaster_lon: Option<f64>,
}

/// Select the best available media node for a new stream.
///
/// Uses multi-dimensional scoring:
///   stream slots (35%), CPU (20%), network ingest (20%), disk (10%), geo (15%).
///
/// Returns `Err` if no healthy node with capacity is available.
/// The caller should surface this as `AppError::NoAvailableMediaNode`.
pub async fn select_node(
    db:      &PgPool,
    request: &PlacementRequest,
) -> Result<CandidateNode> {
    // Nodes that haven't heartbeated in 60s are considered stale.
    let heartbeat_cutoff = Utc::now() - Duration::seconds(60);

    // Pull all active nodes — scoring and filtering done in-memory.
    // The media cluster is small (< 100-200 nodes) so this is efficient.
    let rows = sqlx::query!(
        r#"
        SELECT
            id,
            name,
            region,
            country,
            city,
            hostname,
            latitude            AS "latitude: f64",
            longitude           AS "longitude: f64",
            latency_profile,
            processing_region,
            provider,
            api_base_url,
            api_token_hash,
            rtmp_port,
            hls_port,
            srt_port,
            capacity_streams,
            active_streams,
            cpu_percent         AS "cpu_percent: f64",
            network_in_bps,
            disk_used_bytes,
            network_quality_score AS "network_quality_score: f64",
            last_heartbeat_at
        FROM media_nodes
        WHERE state             = 'active'
          AND last_heartbeat_at > $1
        "#,
        heartbeat_cutoff,
    )
    .fetch_all(db)
    .await?;

    if rows.is_empty() {
        return Err(anyhow!("no active media nodes with recent heartbeats found"));
    }

    // Convert sqlx macro rows to our scoreable struct
    let scoring_rows: Vec<ScoringRow> = rows.into_iter().map(|r| ScoringRow {
        id:                   r.id,
        name:                 r.name,
        region:               r.region,
        country:              r.country,
        city:                 r.city,
        hostname:             r.hostname,
        latitude:             r.latitude,
        longitude:            r.longitude,
        latency_profile:      r.latency_profile,
        processing_region:    r.processing_region,
        provider:             r.provider,
        api_base_url:         r.api_base_url,
        api_token_hash:       r.api_token_hash,
        rtmp_port:            r.rtmp_port,
        hls_port:             r.hls_port,
        srt_port:             Some(r.srt_port),
        capacity_streams:     r.capacity_streams,
        active_streams:       r.active_streams,
        cpu_percent:          r.cpu_percent,
        network_in_bps:       r.network_in_bps,
        disk_used_bytes:      r.disk_used_bytes,
        network_quality_score: r.network_quality_score,
    }).collect();

    // ── Pass 1: score nodes in preferred region ───────────────────────────────
    let candidates = score_candidates(&scoring_rows, request, true);

    // ── Soft region fallback ──────────────────────────────────────────────────
    let candidates = if candidates.is_empty() {
        if request.preferred_region.is_some() {
            tracing::warn!(
                region = ?request.preferred_region,
                broadcaster_country = ?request.broadcaster_country,
                "placement: no eligible nodes in preferred region — falling back to any region"
            );
        }
        score_candidates(&scoring_rows, request, false)
    } else {
        candidates
    };

    // Pick the highest-scoring node
    candidates
        .into_iter()
        .max_by(|a, b| a.placement_score.partial_cmp(&b.placement_score).unwrap_or(std::cmp::Ordering::Equal))
        .ok_or_else(|| {
            anyhow!(
                "no eligible media node found (provider={:?}, region={:?}, broadcaster_country={:?})",
                request.required_provider.as_ref().map(|p| p.to_string()),
                request.preferred_region,
                request.broadcaster_country,
            )
        })
}

// ── Scoring logic ─────────────────────────────────────────────────────────────

fn score_candidates(
    rows:           &[impl NodeInfo],
    request:        &PlacementRequest,
    enforce_region: bool,
) -> Vec<CandidateNode> {
    rows.iter().filter_map(|row| {
        score_one(row, request, enforce_region)
    }).collect()
}

/// Trait to abstract over the sqlx query! row type for testability.
trait NodeInfo {
    fn id(&self)                    -> Uuid;
    fn name(&self)                  -> &str;
    fn region(&self)                -> &str;
    fn country(&self)               -> Option<&str>;
    fn city(&self)                  -> Option<&str>;
    fn hostname(&self)              -> &str;
    fn latitude(&self)              -> Option<f64>;
    fn longitude(&self)             -> Option<f64>;
    fn latency_profile(&self)       -> &serde_json::Value;
    fn processing_region(&self)     -> Option<&str>;
    fn provider(&self)              -> &str;
    fn api_base_url(&self)          -> Option<&str>;
    fn api_token_hash(&self)        -> Option<&str>;
    fn rtmp_port(&self)             -> i32;
    fn hls_port(&self)              -> i32;
    fn srt_port(&self)              -> Option<i32>;
    fn capacity_streams(&self)      -> i32;
    fn active_streams(&self)        -> i32;
    fn cpu_percent(&self)           -> Option<f64>;
    fn network_in_bps(&self)        -> Option<i64>;
    fn disk_used_bytes(&self)       -> Option<i64>;
    fn network_quality_score(&self) -> Option<f64>;
}

/// Concrete row type for scoring — converted from the sqlx query! output.
/// Decouples scoring logic from sqlx's anonymous macro types, enabling
/// unit tests without a DB connection.
#[derive(Debug)]
struct ScoringRow {
    pub id:                   Uuid,
    pub name:                 String,
    pub region:               String,
    pub country:              Option<String>,
    pub city:                 Option<String>,
    pub hostname:             String,
    pub latitude:             Option<f64>,
    pub longitude:            Option<f64>,
    pub latency_profile:      serde_json::Value,
    pub processing_region:    Option<String>,
    pub provider:             String,
    pub api_base_url:         Option<String>,
    pub api_token_hash:       Option<String>,
    pub rtmp_port:            i32,
    pub hls_port:             i32,
    pub srt_port:             Option<i32>,
    pub capacity_streams:     i32,
    pub active_streams:       i32,
    pub cpu_percent:          Option<f64>,
    pub network_in_bps:       Option<i64>,
    pub disk_used_bytes:      Option<i64>,
    pub network_quality_score: Option<f64>,
}

impl NodeInfo for ScoringRow {
    fn id(&self)                    -> Uuid              { self.id }
    fn name(&self)                  -> &str              { &self.name }
    fn region(&self)                -> &str              { &self.region }
    fn country(&self)               -> Option<&str>      { self.country.as_deref() }
    fn city(&self)                  -> Option<&str>      { self.city.as_deref() }
    fn hostname(&self)              -> &str              { &self.hostname }
    fn latitude(&self)              -> Option<f64>       { self.latitude }
    fn longitude(&self)             -> Option<f64>       { self.longitude }
    fn latency_profile(&self)       -> &serde_json::Value { &self.latency_profile }
    fn processing_region(&self)     -> Option<&str>      { self.processing_region.as_deref() }
    fn provider(&self)              -> &str              { &self.provider }
    fn api_base_url(&self)          -> Option<&str>      { self.api_base_url.as_deref() }
    fn api_token_hash(&self)        -> Option<&str>      { self.api_token_hash.as_deref() }
    fn rtmp_port(&self)             -> i32               { self.rtmp_port }
    fn hls_port(&self)              -> i32               { self.hls_port }
    fn srt_port(&self)              -> Option<i32>       { self.srt_port }
    fn capacity_streams(&self)      -> i32               { self.capacity_streams }
    fn active_streams(&self)        -> i32               { self.active_streams }
    fn cpu_percent(&self)           -> Option<f64>       { self.cpu_percent }
    fn network_in_bps(&self)        -> Option<i64>       { self.network_in_bps }
    fn disk_used_bytes(&self)       -> Option<i64>       { self.disk_used_bytes }
    fn network_quality_score(&self) -> Option<f64>       { self.network_quality_score }
}

fn score_one(
    row:            &impl NodeInfo,
    request:        &PlacementRequest,
    enforce_region: bool,
) -> Option<CandidateNode> {
    // Provider filter (hard)
    let provider_type = match row.provider() {
        "antmedia" => ProviderType::AntMedia,
        _          => ProviderType::MediaMtx,
    };
    if let Some(ref required) = request.required_provider {
        if &provider_type != required {
            return None;
        }
    }

    // Region filter (soft in pass 2)
    if enforce_region {
        if let Some(ref preferred) = request.preferred_region {
            if row.region() != preferred.as_str() {
                return None;
            }
        }
    }

    // Capacity check with safety margin
    let safe_capacity = (row.capacity_streams() as f64 * CAPACITY_SAFETY_MARGIN) as i32;
    let available_slots = safe_capacity - row.active_streams();
    if available_slots <= 0 {
        tracing::debug!(
            node     = row.name(),
            capacity = row.capacity_streams(),
            active   = row.active_streams(),
            "placement: node excluded — at capacity"
        );
        return None;
    }

    let api_base_url = match row.api_base_url() {
        Some(u) => u.to_string(),
        None => {
            tracing::warn!(node = row.name(), "placement: node excluded — missing api_base_url");
            return None;
        }
    };

    // ── Multi-dimensional scoring ─────────────────────────────────────────────

    // 1. Slot score (35 pts): fraction of safe capacity remaining
    let slot_fraction = available_slots as f64 / row.capacity_streams() as f64;
    let slot_score    = slot_fraction.clamp(0.0, 1.0) * W_SLOT;

    // 2. CPU score (20 pts): lower CPU = higher score
    let cpu_pct    = row.cpu_percent().unwrap_or(50.0); // 50% if unknown = neutral
    let cpu_score  = (1.0 - (cpu_pct / 100.0).clamp(0.0, 1.0)) * W_CPU;

    // 3. Network score (20 pts): lower inbound bandwidth = more headroom
    //    Based on bytes/sec against a 1 Gbps reference ceiling.
    //    Optionally boosted by network_quality_score (peering to YouTube/Facebook).
    let net_in         = row.network_in_bps().unwrap_or(0) as f64;
    let net_fraction   = (net_in / MAX_NETWORK_IN_BPS).clamp(0.0, 1.0);
    // network_quality_score: 0-100 → 0.0-1.0 bonus factor on top of inbound
    let nq_bonus       = row.network_quality_score().unwrap_or(50.0) / 100.0 * 0.2;
    let network_score  = ((1.0 - net_fraction) + nq_bonus).clamp(0.0, 1.0) * W_NETWORK;

    // 4. Disk score (10 pts): lower disk usage = more rolling DVR headroom
    let disk_used     = row.disk_used_bytes().unwrap_or(0) as f64;
    let disk_fraction = (disk_used / MAX_DISK_BYTES).clamp(0.0, 1.0);
    let disk_score    = (1.0 - disk_fraction) * W_DISK;

    // 5. Geo score (15 pts): proximity of broadcaster to this node
    //
    //    Priority order:
    //    a) latency_profile JSON lookup: if the node has a measured P50 RTT
    //       for the broadcaster's region, use that for the most accurate score.
    //    b) Haversine distance from node coordinates to broadcaster coordinates.
    //       If broadcaster_lat/lon is provided, use that directly.
    //    c) Neutral fallback (7.5 pts = half of 15) when no data is available.
    let geo_score = compute_geo_score(row, request);

    let placement_score = slot_score + cpu_score + network_score + disk_score + geo_score;

    tracing::debug!(
        node            = row.name(),
        region          = row.region(),
        country         = row.country().unwrap_or("?"),
        available_slots = available_slots,
        cpu_pct         = cpu_pct,
        net_in_mbps     = net_in / 125_000.0,
        disk_used_gb    = disk_used / 1_000_000_000.0,
        geo_score       = geo_score,
        score           = placement_score,
        "placement: scored candidate"
    );

    Some(CandidateNode {
        id:               row.id(),
        name:             row.name().to_string(),
        region:           row.region().to_string(),
        country:          row.country().map(|s| s.to_string()),
        city:             row.city().map(|s| s.to_string()),
        provider_type,
        api_base_url,
        hostname:         row.hostname().to_string(),
        api_token_hash:   row.api_token_hash().map(|s| s.to_string()),
        rtmp_port:        row.rtmp_port(),
        hls_port:         row.hls_port(),
        srt_port:         row.srt_port(),
        processing_region: row.processing_region().map(|s| s.to_string()),
        available_slots,
        cpu_percent:      Some(cpu_pct),
        placement_score,
    })
}

// ── Geo scoring helpers ───────────────────────────────────────────────────────

fn compute_geo_score(row: &impl NodeInfo, request: &PlacementRequest) -> f64 {
    // Path a: latency_profile lookup by broadcaster region
    if let Some(ref region) = request.preferred_region {
        if let Some(latency_ms) = lookup_latency_profile(row.latency_profile(), region) {
            return latency_ms_to_geo_score(latency_ms);
        }
    }
    // Also try by broadcaster country (e.g. "IN", "DE")
    if let Some(ref country) = request.broadcaster_country {
        if let Some(latency_ms) = lookup_latency_profile(row.latency_profile(), country) {
            return latency_ms_to_geo_score(latency_ms);
        }
    }

    // Path b: haversine from node coordinates to broadcaster coordinates
    if let (Some(b_lat), Some(b_lon)) = (request.broadcaster_lat, request.broadcaster_lon) {
        if let (Some(n_lat), Some(n_lon)) = (row.latitude(), row.longitude()) {
            let dist_km = haversine_km(b_lat, b_lon, n_lat, n_lon);
            return distance_km_to_geo_score(dist_km);
        }
    }

    // Path c: country-match bonus — same country as broadcaster gets a bonus
    if let Some(ref bcast_country) = request.broadcaster_country {
        if let Some(node_country) = row.country() {
            if node_country.eq_ignore_ascii_case(bcast_country) {
                // Same country → 12/15 pts (good but not perfect — still load-balanced)
                return 12.0;
            }
        }
    }

    // Neutral fallback
    GEO_SCORE_NEUTRAL
}

/// Look up a measured P50 latency from the node's latency_profile JSON.
/// Tries the key directly; also tries lowercase and uppercase variants.
fn lookup_latency_profile(profile: &serde_json::Value, key: &str) -> Option<f64> {
    profile.get(key)
        .or_else(|| profile.get(&key.to_lowercase()))
        .or_else(|| profile.get(&key.to_uppercase()))
        .and_then(|v| v.as_f64())
}

/// Convert a measured P50 RTT latency (ms) to a geo score (0.0–15.0).
/// Lower latency = higher score. Above GEO_MAX_LATENCY_MS = 0 pts.
fn latency_ms_to_geo_score(latency_ms: f64) -> f64 {
    let fraction = 1.0 - (latency_ms / GEO_MAX_LATENCY_MS).clamp(0.0, 1.0);
    fraction * W_GEO
}

/// Convert a haversine distance (km) to a geo score (0.0–15.0).
/// 0 km = 15 pts. 10,000 km+ = 0 pts (half-earth distance).
fn distance_km_to_geo_score(dist_km: f64) -> f64 {
    const MAX_DIST_KM: f64 = 10_000.0;
    let fraction = 1.0 - (dist_km / MAX_DIST_KM).clamp(0.0, 1.0);
    fraction * W_GEO
}

/// Haversine great-circle distance between two WGS84 coordinate pairs (km).
fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let dlat = (lat2 - lat1).to_radians();
    let dlon = (lon2 - lon1).to_radians();
    let lat1r = lat1.to_radians();
    let lat2r = lat2.to_radians();

    let a = (dlat / 2.0).sin().powi(2)
          + lat1r.cos() * lat2r.cos() * (dlon / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().asin();

    EARTH_RADIUS_KM * c
}

// ── Atomic slot claim ─────────────────────────────────────────────────────────

/// Atomically claim one stream slot on a media node.
///
/// Uses `SELECT FOR UPDATE SKIP LOCKED` inside a transaction to eliminate the
/// TOCTOU race between placement selection and slot assignment. Under concurrent
/// stream creation requests, only one request can hold the row lock at a time.
///
/// Returns:
///   - `Ok(true)`  — slot claimed; `active_streams` was incremented.
///   - `Ok(false)` — node is at capacity, offline, or stale; caller must retry.
///   - `Err(_)`    — database error.
///
/// Unlike the old optimistic `node_has_capacity` check (which reads then
/// writes as separate queries), this function never lets two concurrent
/// requests both believe they claimed the same slot.
pub async fn claim_node_slot(db: &PgPool, node_id: Uuid) -> Result<bool> {
    let mut tx = db.begin().await?;

    // Lock the row exclusively. SKIP LOCKED means if another transaction already
    // holds the lock, we return immediately rather than waiting — the caller
    // can fall back to a different node or return an error.
    let row = sqlx::query!(
        r#"
        SELECT
            capacity_streams,
            active_streams,
            state,
            last_heartbeat_at
        FROM  media_nodes
        WHERE id = $1
        FOR UPDATE SKIP LOCKED
        "#,
        node_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let row = match row {
        // SKIP LOCKED returned no row — another transaction owns the lock.
        // Treat as "node busy / no capacity" for this request.
        None => {
            tx.rollback().await?;
            return Ok(false);
        }
        Some(r) => r,
    };

    // Verify node is still healthy.
    if row.state != "active" {
        tx.rollback().await?;
        return Ok(false);
    }

    let heartbeat_cutoff = Utc::now() - Duration::seconds(60);
    if row.last_heartbeat_at.map(|h| h < heartbeat_cutoff).unwrap_or(true) {
        tx.rollback().await?;
        return Ok(false);
    }

    // Verify capacity with safety margin.
    let safe_capacity = (row.capacity_streams as f64 * CAPACITY_SAFETY_MARGIN) as i32;
    if row.active_streams >= safe_capacity {
        tx.rollback().await?;
        return Ok(false);
    }

    // Claim the slot — increment active_streams atomically within the lock.
    sqlx::query!(
        "UPDATE media_nodes
         SET    active_streams = active_streams + 1,
                updated_at     = NOW()
         WHERE  id = $1",
        node_id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(true)
}

/// Check if a specific node has capacity — read-only, non-locking.
///
/// Used by the reconciler and health checks. For stream placement, use
/// `claim_node_slot` instead (which is atomic and race-safe).
pub async fn node_has_capacity(db: &PgPool, node_id: Uuid) -> Result<bool> {
    let row = sqlx::query!(
        r#"
        SELECT
            capacity_streams,
            active_streams,
            state,
            last_heartbeat_at
        FROM media_nodes
        WHERE id = $1
        "#,
        node_id,
    )
    .fetch_optional(db)
    .await?;

    let row = match row {
        Some(r) => r,
        None    => return Ok(false),
    };

    if row.state != "active" {
        return Ok(false);
    }

    let heartbeat_cutoff = Utc::now() - Duration::seconds(60);
    if row.last_heartbeat_at.map(|h| h < heartbeat_cutoff).unwrap_or(true) {
        return Ok(false);
    }

    let safe_capacity = (row.capacity_streams as f64 * CAPACITY_SAFETY_MARGIN) as i32;
    Ok(row.active_streams < safe_capacity)
}

// ── Unit tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn make_row(
        name:             &str,
        region:           &str,
        country:          Option<&str>,
        capacity:         i32,
        active:           i32,
        cpu_pct:          f64,
        net_in_bps:       i64,
        disk_used_bytes:  i64,
        lat:              Option<f64>,
        lon:              Option<f64>,
    ) -> ScoringRow {
        ScoringRow {
            id:                   Uuid::new_v4(),
            name:                 name.to_string(),
            region:               region.to_string(),
            country:              country.map(|s| s.to_string()),
            city:                 None,
            hostname:             format!("{}.internal", name),
            latitude:             lat,
            longitude:            lon,
            latency_profile:      json!({}),
            processing_region:    Some(region.to_string()),
            provider:             "mediamtx".to_string(),
            api_base_url:         Some("http://10.0.0.1:9997".to_string()),
            api_token_hash:       None,
            rtmp_port:            1935,
            hls_port:             8888,
            srt_port:             Some(8890),
            capacity_streams:     capacity,
            active_streams:       active,
            cpu_percent:          Some(cpu_pct),
            network_in_bps:       Some(net_in_bps),
            disk_used_bytes:      Some(disk_used_bytes),
            network_quality_score: Some(75.0),
        }
    }

    #[test]
    fn test_high_bitrate_node_scores_lower_than_low_bitrate() {
        let req = PlacementRequest::default();

        // Node A: 10 streams, 80% network (heavy 4K traffic)
        let node_a = make_row("A", "us", Some("US"), 20, 5, 30.0, 100_000_000, 500_000_000_000, None, None);
        // Node B: 10 streams, 10% network (light 360p traffic)
        let node_b = make_row("B", "us", Some("US"), 20, 5, 30.0, 12_500_000, 100_000_000_000, None, None);

        let scored_a = score_one(&node_a, &req, false).unwrap();
        let scored_b = score_one(&node_b, &req, false).unwrap();

        assert!(
            scored_b.placement_score > scored_a.placement_score,
            "Node with lower network load should score higher: B={:.1} vs A={:.1}",
            scored_b.placement_score, scored_a.placement_score
        );
    }

    #[test]
    fn test_at_capacity_node_excluded() {
        let req = PlacementRequest::default();
        // 14 active out of 20 capacity = 70% → excluded (at safety margin)
        let node = make_row("full", "us", Some("US"), 20, 14, 20.0, 0, 0, None, None);
        assert!(score_one(&node, &req, false).is_none());
    }

    #[test]
    fn test_below_capacity_node_included() {
        let req = PlacementRequest::default();
        // 13 active out of 20 capacity = 65% → included
        let node = make_row("ok", "us", Some("US"), 20, 13, 20.0, 0, 0, None, None);
        assert!(score_one(&node, &req, false).is_some());
    }

    #[test]
    fn test_region_filter_enforced_in_pass1() {
        let req = PlacementRequest {
            preferred_region:    Some("eu".to_string()),
            required_provider:   None,
            broadcaster_country: None,
            broadcaster_lat:     None,
            broadcaster_lon:     None,
        };
        let us_node = make_row("us-01", "us", Some("US"), 20, 5, 30.0, 0, 0, None, None);
        // Pass 1 enforces region — US node should be excluded
        assert!(score_one(&us_node, &req, true).is_none());
        // Pass 2 does not enforce region — US node should be included
        assert!(score_one(&us_node, &req, false).is_some());
    }

    #[test]
    fn test_same_country_gets_geo_bonus() {
        // Broadcaster is in India. Node A = India, Node B = Singapore.
        // Both equal on all other dimensions.
        let req = PlacementRequest {
            preferred_region:    None,
            required_provider:   None,
            broadcaster_country: Some("IN".to_string()),
            broadcaster_lat:     None,
            broadcaster_lon:     None,
        };

        let india_node = make_row("in-01", "ap-south", Some("IN"), 20, 5, 30.0, 10_000_000, 200_000_000_000, None, None);
        let sg_node    = make_row("sg-01", "ap-southeast", Some("SG"), 20, 5, 30.0, 10_000_000, 200_000_000_000, None, None);

        let scored_india = score_one(&india_node, &req, false).unwrap();
        let scored_sg    = score_one(&sg_node, &req, false).unwrap();

        assert!(
            scored_india.placement_score > scored_sg.placement_score,
            "India node should score higher for India broadcaster: in={:.1} sg={:.1}",
            scored_india.placement_score, scored_sg.placement_score
        );
    }

    #[test]
    fn test_haversine_distance() {
        // Mumbai (19.08°N, 72.88°E) to Frankfurt (50.11°N, 8.68°E)
        let dist = haversine_km(19.08, 72.88, 50.11, 8.68);
        // Should be approximately 7,000-7,200 km
        assert!(dist > 6_000.0 && dist < 8_000.0, "Mumbai-Frankfurt dist: {:.0} km", dist);
    }

    #[test]
    fn test_latency_profile_lookup() {
        let mut row = make_row("in-01", "ap-south", Some("IN"), 20, 5, 30.0, 0, 0, None, None);
        row.latency_profile = serde_json::json!({
            "IN": 12,
            "SG": 45,
            "DE": 145
        });

        let req = PlacementRequest {
            preferred_region:    None,
            required_provider:   None,
            broadcaster_country: Some("IN".to_string()),
            broadcaster_lat:     None,
            broadcaster_lon:     None,
        };

        let geo = compute_geo_score(&row, &req);
        // 12ms → fraction = 1 - 12/300 = 0.96 → score = 0.96 * 15 ≈ 14.4
        assert!(geo > 14.0, "Low-latency node should get high geo score: {:.1}", geo);
    }

    #[test]
    fn test_fresh_node_score() {
        let req = PlacementRequest::default();
        // Empty node: no streams, 0% cpu, 0 network, 0 disk
        let node = make_row("fresh", "us", Some("US"), 20, 0, 0.0, 0, 0, None, None);
        let scored = score_one(&node, &req, false).unwrap();
        // Expect high score (>75) for a completely idle node
        assert!(scored.placement_score > 75.0, "Fresh node should score >75: {}", scored.placement_score);
    }

    // ── claim_node_slot capacity boundary ────────────────────────────────────
    // Pure logic tests — no DB needed. We verify the safety margin calculation
    // that claim_node_slot uses before deciding to increment.

    #[test]
    fn claim_slot_capacity_math_at_safety_boundary() {
        // capacity=20, safety=70% → safe_capacity=14
        let capacity: i32 = 20;
        let safe = (capacity as f64 * CAPACITY_SAFETY_MARGIN) as i32;
        assert_eq!(safe, 14, "safety margin must yield 14 for capacity=20");

        // active=13 → slot available
        assert!(13 < safe, "active=13 must be below safe_capacity=14");
        // active=14 → no slot (at limit)
        assert!(!(14 < safe), "active=14 must be rejected (at safe limit)");
        // active=15 → no slot (over limit)
        assert!(!(15 < safe), "active=15 must be rejected (over limit)");
    }

    #[test]
    fn claim_slot_capacity_math_rounds_down() {
        // capacity=3, safety=70% → safe_capacity=2 (floors 2.1)
        let capacity: i32 = 3;
        let safe = (capacity as f64 * CAPACITY_SAFETY_MARGIN) as i32;
        assert_eq!(safe, 2, "capacity=3 with 70% margin must floor to safe_capacity=2");
    }

    #[test]
    fn claim_slot_capacity_math_capacity_one() {
        // Edge case: capacity=1, safety=70% → safe_capacity=0 (floors 0.7)
        // Meaning: a node declared as capacity=1 can NEVER be scheduled.
        // This is expected — operators must set capacity >= 2 to be schedulable.
        let capacity: i32 = 1;
        let safe = (capacity as f64 * CAPACITY_SAFETY_MARGIN) as i32;
        assert_eq!(safe, 0, "capacity=1 floors to 0 safe slots — node is never scheduled");
    }
}
