//! Database integration tests — require a live PostgreSQL connection.
//!
//! These tests are gated behind the `integration` feature flag so they are
//! excluded from the standard `cargo test` run (which has no database).
//!
//! # Running
//!
//! ```bash
//! # Start the local stack first:
//! docker compose -f clippingtool-infra/docker-compose.yml up -d postgres
//!
//! # Export the test DB URL (sqlx::test creates an isolated schema per test):
//! export DATABASE_URL=postgres://clippingtool:devpassword@localhost:5432/clippingtool
//!
//! # Run integration tests only:
//! cargo test --features integration --test db_integration_tests -- --test-threads=4
//! ```
//!
//! Each `#[sqlx::test]` function gets its own isolated database with all
//! migrations applied — tests cannot affect each other regardless of parallelism.
//!
//! # Why inline the logic?
//!
//! Rather than importing from the library crate (which drags in all handler
//! modules and their dependencies), these tests inline the DB query logic.
//! This keeps the test compilation fast and the dependency graph narrow.
//! The queries mirror the exact SQL in the production code — any drift here
//! will catch schema mismatches at test time.

#![cfg(feature = "integration")]

use sqlx::PgPool;
use uuid::Uuid;
use chrono::Utc;

/// Safety margin matching `CAPACITY_SAFETY_MARGIN` in scheduler.rs
const CAPACITY_SAFETY_MARGIN: f64 = 0.70;

fn safe_capacity(capacity: i32) -> i32 {
    (capacity as f64 * CAPACITY_SAFETY_MARGIN) as i32
}

// ── Test helpers ──────────────────────────────────────────────────────────────

async fn insert_test_node(
    pool:             &PgPool,
    name:             &str,
    region:           &str,
    capacity_streams: i32,
    active_streams:   i32,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query!(
        r#"
        INSERT INTO media_nodes (
            id, name, hostname, region, state,
            capacity_streams, active_streams,
            provider, api_base_url, rtmp_port, hls_port, srt_port,
            last_heartbeat_at, registered_at, updated_at
        ) VALUES (
            $1, $2, 'test-host', $3, 'active',
            $4, $5,
            'mediamtx', 'http://test-node:9997', 1935, 8888, 8890,
            NOW(), NOW(), NOW()
        )
        "#,
        id, name, region, capacity_streams, active_streams,
    )
    .execute(pool)
    .await
    .expect("insert test node");
    id
}

/// Atomic slot claim — mirrors `claim_node_slot` in scheduler.rs.
/// Returns true if a slot was claimed (active_streams incremented), false if at capacity.
async fn claim_node_slot(pool: &PgPool, node_id: Uuid) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let row = sqlx::query!(
        r#"
        SELECT capacity_streams, active_streams, state, last_heartbeat_at
        FROM   media_nodes
        WHERE  id = $1
        FOR UPDATE SKIP LOCKED
        "#,
        node_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let row = match row {
        None => { tx.rollback().await?; return Ok(false); }
        Some(r) => r,
    };

    if row.state != "active" {
        tx.rollback().await?;
        return Ok(false);
    }

    let heartbeat_cutoff = Utc::now() - chrono::Duration::seconds(60);
    if row.last_heartbeat_at.map(|h| h < heartbeat_cutoff).unwrap_or(true) {
        tx.rollback().await?;
        return Ok(false);
    }

    let cap = safe_capacity(row.capacity_streams);
    if row.active_streams >= cap {
        tx.rollback().await?;
        return Ok(false);
    }

    sqlx::query!(
        "UPDATE media_nodes SET active_streams = active_streams + 1, updated_at = NOW() WHERE id = $1",
        node_id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(true)
}

// ── select_node equivalent — minimal in-test version ─────────────────────────

/// Returns the node_id of the best available node, or None.
async fn find_available_node(pool: &PgPool, preferred_region: Option<&str>) -> Option<Uuid> {
    let heartbeat_cutoff = Utc::now() - chrono::Duration::seconds(60);
    let rows = sqlx::query!(
        r#"
        SELECT id, region, capacity_streams, active_streams
        FROM   media_nodes
        WHERE  state = 'active' AND last_heartbeat_at > $1
        ORDER  BY (capacity_streams - active_streams) DESC
        "#,
        heartbeat_cutoff,
    )
    .fetch_all(pool)
    .await
    .ok()?;

    // Apply safety margin filter
    let candidates: Vec<_> = rows.iter()
        .filter(|r| r.active_streams < safe_capacity(r.capacity_streams))
        .collect();

    if candidates.is_empty() {
        return None;
    }

    // Prefer region match when specified
    if let Some(region) = preferred_region {
        if let Some(m) = candidates.iter().find(|r| r.region == region) {
            return Some(m.id);
        }
    }
    Some(candidates[0].id)
}

// ── Tests: placement ──────────────────────────────────────────────────────────

#[sqlx::test(migrations = "migrations")]
async fn select_node_returns_candidate_when_node_available(pool: PgPool) {
    insert_test_node(&pool, "node-01", "bom", 20, 0).await;

    let result = find_available_node(&pool, None).await;
    assert!(result.is_some(), "must find a node when one is active and has capacity");
}

#[sqlx::test(migrations = "migrations")]
async fn select_node_errors_when_no_active_nodes(pool: PgPool) {
    // No nodes inserted
    let result = find_available_node(&pool, None).await;
    assert!(result.is_none(), "must return None when no active nodes exist");
}

#[sqlx::test(migrations = "migrations")]
async fn select_node_excludes_node_at_safe_capacity(pool: PgPool) {
    // capacity=20, active=14 → at 70% safe limit → excluded
    insert_test_node(&pool, "full-node", "bom", 20, 14).await;

    let result = find_available_node(&pool, None).await;
    assert!(result.is_none(), "must return None when only node is at safe capacity");
}

#[sqlx::test(migrations = "migrations")]
async fn select_node_prefers_region_match(pool: PgPool) {
    insert_test_node(&pool, "bom-node", "bom", 20, 10).await;
    insert_test_node(&pool, "sin-node", "sin", 20, 0).await; // more capacity, wrong region

    let result = find_available_node(&pool, Some("bom")).await;
    assert!(result.is_some(), "must find a node for region bom");

    // Verify it selected the bom node, not sin (region preference wins)
    let selected_id = result.unwrap();
    let region: String = sqlx::query_scalar!(
        "SELECT region FROM media_nodes WHERE id = $1", selected_id
    )
    .fetch_one(&pool)
    .await
    .expect("fetch region");
    assert_eq!(region, "bom", "must prefer the bom-region node when preferred_region=bom");
}

// ── Tests: claim_node_slot ────────────────────────────────────────────────────

#[sqlx::test(migrations = "migrations")]
async fn claim_node_slot_increments_active_streams(pool: PgPool) {
    let node_id = insert_test_node(&pool, "claim-node", "bom", 20, 0).await;

    let claimed = claim_node_slot(&pool, node_id).await.expect("claim failed");
    assert!(claimed, "slot must be claimable on a fresh node");

    let active: i32 = sqlx::query_scalar!(
        "SELECT active_streams FROM media_nodes WHERE id = $1", node_id
    )
    .fetch_one(&pool)
    .await
    .expect("fetch active_streams");
    assert_eq!(active, 1, "active_streams must be 1 after claiming one slot");
}

#[sqlx::test(migrations = "migrations")]
async fn claim_node_slot_rejects_when_at_safe_capacity(pool: PgPool) {
    // capacity=20, active=14 → at 70% safe limit
    let node_id = insert_test_node(&pool, "full-node", "bom", 20, 14).await;

    let claimed = claim_node_slot(&pool, node_id).await.expect("claim call failed");
    assert!(!claimed, "slot must be rejected at safe capacity");

    let active: i32 = sqlx::query_scalar!(
        "SELECT active_streams FROM media_nodes WHERE id = $1", node_id
    )
    .fetch_one(&pool)
    .await
    .expect("fetch active_streams");
    assert_eq!(active, 14, "active_streams must not change on rejected claim");
}

#[sqlx::test(migrations = "migrations")]
async fn claim_node_slot_sequential_claims_news_channel_node(pool: PgPool) {
    // News channel node: capacity=3, safe_capacity=2
    let node_id = insert_test_node(&pool, "news-node", "bom", 3, 0).await;

    let c1 = claim_node_slot(&pool, node_id).await.expect("claim 1");
    let c2 = claim_node_slot(&pool, node_id).await.expect("claim 2");
    let c3 = claim_node_slot(&pool, node_id).await.expect("claim 3"); // must fail

    assert!(c1, "slot 1 of 2 must be claimable");
    assert!(c2, "slot 2 of 2 must be claimable");
    assert!(!c3, "slot 3 must be rejected (safe_capacity=2 for capacity=3)");

    let active: i32 = sqlx::query_scalar!(
        "SELECT active_streams FROM media_nodes WHERE id = $1", node_id
    )
    .fetch_one(&pool)
    .await
    .expect("fetch active_streams");
    assert_eq!(active, 2, "active_streams must be exactly 2 (safe limit for capacity=3)");
}

#[sqlx::test(migrations = "migrations")]
async fn claim_node_slot_returns_false_for_nonexistent_node(pool: PgPool) {
    let nonexistent = Uuid::new_v4();
    let result = claim_node_slot(&pool, nonexistent).await.expect("call failed");
    assert!(!result, "claim on nonexistent node must return false (SKIP LOCKED returns 0 rows)");
}

#[sqlx::test(migrations = "migrations")]
async fn claim_node_slot_concurrent_respects_safe_capacity(pool: PgPool) {
    // capacity=3, safe_capacity=2 → exactly 2 concurrent claims should succeed
    let node_id = insert_test_node(&pool, "race-node", "bom", 3, 0).await;

    let pool = std::sync::Arc::new(pool);
    let (r1, r2, r3, r4) = tokio::join!(
        claim_node_slot(&pool, node_id),
        claim_node_slot(&pool, node_id),
        claim_node_slot(&pool, node_id),
        claim_node_slot(&pool, node_id),
    );

    let results = [r1, r2, r3, r4];
    let successes = results.iter().filter(|r| matches!(r, Ok(true))).count();

    // Due to SKIP LOCKED, some may return Ok(false) (skipped) or Ok(false) (at capacity).
    // The DB constraint is: active_streams must never exceed safe_capacity=2.
    let active: i32 = sqlx::query_scalar!(
        "SELECT active_streams FROM media_nodes WHERE id = $1", node_id
    )
    .fetch_one(pool.as_ref())
    .await
    .expect("fetch active_streams");

    assert_eq!(active, successes as i32,
        "active_streams ({active}) must equal the number of successful claims ({successes})");
    assert!(active <= 2,
        "active_streams ({active}) must never exceed safe_capacity=2 regardless of concurrency");
}

// ── Tests: cursor-based pagination ────────────────────────────────────────────

#[sqlx::test(migrations = "migrations")]
async fn streams_cursor_pagination_pages_correctly(pool: PgPool) {
    let org_id = Uuid::new_v4();
    sqlx::query!(
        "INSERT INTO organizations (id, name, slug, created_at, updated_at)
         VALUES ($1, 'Test Org', $2, NOW(), NOW())",
        org_id,
        format!("test-{}", &org_id.to_string()[..8]),
    )
    .execute(&pool)
    .await
    .expect("insert org");

    // Insert 5 streams with staggered timestamps (newest = stream-0)
    for i in 0i64..5 {
        let ts = Utc::now() - chrono::Duration::milliseconds(i * 100);
        sqlx::query!(
            r#"INSERT INTO streams
               (id, organization_id, name, stream_key, desired_state, actual_state, created_at, updated_at)
               VALUES ($1, $2, $3, $4, 'stopped', 'stopped', $5, $5)"#,
            Uuid::new_v4(), org_id,
            format!("stream-{i}"), format!("sk-test-{i}"), ts,
        )
        .execute(&pool)
        .await
        .expect("insert stream");
    }

    // Page 1: limit=3, no cursor → newest 3
    let page1 = sqlx::query!(
        r#"SELECT id, created_at FROM streams
           WHERE organization_id = $1 AND deleted_at IS NULL
             AND ($3::timestamptz IS NULL OR created_at < $3)
           ORDER BY created_at DESC LIMIT $2"#,
        org_id, 3i64, Option::<chrono::DateTime<Utc>>::None,
    )
    .fetch_all(&pool).await.expect("page 1");

    assert_eq!(page1.len(), 3, "page 1 must return exactly 3 streams");

    let cursor = page1.last().unwrap().created_at;

    // Page 2: cursor from page 1 → remaining 2
    let page2 = sqlx::query!(
        r#"SELECT id, created_at FROM streams
           WHERE organization_id = $1 AND deleted_at IS NULL
             AND ($3::timestamptz IS NULL OR created_at < $3)
           ORDER BY created_at DESC LIMIT $2"#,
        org_id, 3i64, cursor,
    )
    .fetch_all(&pool).await.expect("page 2");

    assert_eq!(page2.len(), 2, "page 2 must return the remaining 2 streams");

    // No overlap between pages
    let ids_p1: std::collections::HashSet<Uuid> = page1.iter().map(|r| r.id).collect();
    let ids_p2: std::collections::HashSet<Uuid> = page2.iter().map(|r| r.id).collect();
    assert!(ids_p1.is_disjoint(&ids_p2), "pages must not overlap");
    assert_eq!(ids_p1.len() + ids_p2.len(), 5, "all 5 streams must appear exactly once");
}

#[sqlx::test(migrations = "migrations")]
async fn clips_cursor_pagination_respects_status_filter(pool: PgPool) {
    let org_id = Uuid::new_v4();
    sqlx::query!(
        "INSERT INTO organizations (id, name, slug, created_at, updated_at)
         VALUES ($1, 'Filter Org', $2, NOW(), NOW())",
        org_id,
        format!("filter-{}", &org_id.to_string()[..8]),
    )
    .execute(&pool)
    .await
    .expect("insert org");

    // Insert 3 ready + 2 failed clips
    for i in 0i64..3 {
        sqlx::query!(
            r#"INSERT INTO clips
               (id, organization_id, title, status, created_at, updated_at)
               VALUES ($1, $2, $3, 'ready', NOW() - ($4 || ' milliseconds')::interval, NOW())"#,
            Uuid::new_v4(), org_id, format!("ready-clip-{i}"), i * 50,
        )
        .execute(&pool).await.expect("insert ready clip");
    }
    for i in 0i64..2 {
        sqlx::query!(
            r#"INSERT INTO clips
               (id, organization_id, title, status, created_at, updated_at)
               VALUES ($1, $2, $3, 'failed', NOW() - ($4 || ' milliseconds')::interval, NOW())"#,
            Uuid::new_v4(), org_id, format!("failed-clip-{i}"), (i + 3) * 50,
        )
        .execute(&pool).await.expect("insert failed clip");
    }

    // Query with status=ready filter
    let ready_rows = sqlx::query!(
        r#"SELECT id FROM clips
           WHERE organization_id = $1 AND deleted_at IS NULL
             AND ($3::text IS NULL OR status = $3)
             AND ($4::timestamptz IS NULL OR created_at < $4)
           ORDER BY created_at DESC LIMIT $2"#,
        org_id, 10i64, Some("ready"),
        Option::<chrono::DateTime<Utc>>::None,
    )
    .fetch_all(&pool).await.expect("filter ready");

    assert_eq!(ready_rows.len(), 3, "status filter must return only 3 ready clips");

    // Query with status=failed filter
    let failed_rows = sqlx::query!(
        r#"SELECT id FROM clips
           WHERE organization_id = $1 AND deleted_at IS NULL
             AND ($3::text IS NULL OR status = $3)
             AND ($4::timestamptz IS NULL OR created_at < $4)
           ORDER BY created_at DESC LIMIT $2"#,
        org_id, 10i64, Some("failed"),
        Option::<chrono::DateTime<Utc>>::None,
    )
    .fetch_all(&pool).await.expect("filter failed");

    assert_eq!(failed_rows.len(), 2, "status filter must return only 2 failed clips");
}
