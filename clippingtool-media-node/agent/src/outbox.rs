//! SQLite Outbox Engine for Autonomous Media Agent.
//!
//! Provides a durable, crash-safe outbox to track TS segments from local NVMe
//! to R2 object storage.
//!
//! State machine transitions:
//!   pending -> uploading -> uploaded -> verified -> local_deleted
//!   uploading -> failed_retry (retry_count < max) -> pending
//!   failed_retry -> lost (retry_count >= max)

use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutboxStatus {
    Pending,
    Uploading,
    Uploaded,
    Verified,
    LocalDeleted,
    FailedRetry,
    Lost,
}

impl OutboxStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            OutboxStatus::Pending => "pending",
            OutboxStatus::Uploading => "uploading",
            OutboxStatus::Uploaded => "uploaded",
            OutboxStatus::Verified => "verified",
            OutboxStatus::LocalDeleted => "local_deleted",
            OutboxStatus::FailedRetry => "failed_retry",
            OutboxStatus::Lost => "lost",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "pending" => OutboxStatus::Pending,
            "uploading" => OutboxStatus::Uploading,
            "uploaded" => OutboxStatus::Uploaded,
            "verified" => OutboxStatus::Verified,
            "local_deleted" => OutboxStatus::LocalDeleted,
            "failed_retry" => OutboxStatus::FailedRetry,
            "lost" => OutboxStatus::Lost,
            _ => OutboxStatus::Pending,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OutboxEntry {
    pub id: i64,
    pub stream_id: String,
    pub file_path: String,
    pub object_key: String,
    pub file_size_bytes: u64,
    pub start_epoch_ms: i64,
    pub duration_ms: i64,
    pub sequence_num: i64,
    pub checksum: Option<String>,
    pub status: OutboxStatus,
    pub retry_count: u32,
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub uploaded_at: Option<i64>,
    pub verified_at: Option<i64>,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct NewOutboxEntry {
    pub stream_id: String,
    pub file_path: String,
    pub object_key: String,
    pub file_size_bytes: u64,
    pub start_epoch_ms: i64,
    pub duration_ms: i64,
    pub sequence_num: i64,
}

#[derive(Debug, Clone, Default)]
pub struct OutboxStats {
    pub pending: u64,
    pub uploading: u64,
    pub uploaded: u64,
    pub verified: u64,
    pub local_deleted: u64,
    pub failed_retry: u64,
    pub lost: u64,
}

#[derive(Clone)]
pub struct OutboxDb {
    conn: Arc<Mutex<Connection>>,
    path: PathBuf,
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl OutboxDb {
    /// Initialize or open an outbox database at the given path.
    pub fn new<P: AsRef<Path>>(path: P) -> Result<Self> {
        let p = path.as_ref().to_path_buf();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed creating parent dir for outbox db {:?}", parent))?;
        }

        let conn = Connection::open(&p)
            .with_context(|| format!("failed opening outbox sqlite db at {:?}", p))?;

        // Durability and crash safety pragmas
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;

            CREATE TABLE IF NOT EXISTS segment_outbox (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                stream_id TEXT NOT NULL,
                file_path TEXT NOT NULL UNIQUE,
                object_key TEXT NOT NULL,
                file_size_bytes INTEGER NOT NULL,
                start_epoch_ms INTEGER NOT NULL,
                duration_ms INTEGER NOT NULL,
                sequence_num INTEGER NOT NULL,
                checksum TEXT,
                status TEXT NOT NULL,
                retry_count INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                uploaded_at INTEGER,
                verified_at INTEGER,
                deleted_at INTEGER
            );

            CREATE INDEX IF NOT EXISTS idx_outbox_status ON segment_outbox (status);
            CREATE INDEX IF NOT EXISTS idx_outbox_stream_seq ON segment_outbox (stream_id, sequence_num);
            CREATE INDEX IF NOT EXISTS idx_outbox_cleanup ON segment_outbox (status, start_epoch_ms);
            "#,
        )?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path: p,
        })
    }

    /// Open in-memory database for testing.
    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS segment_outbox (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                stream_id TEXT NOT NULL,
                file_path TEXT NOT NULL UNIQUE,
                object_key TEXT NOT NULL,
                file_size_bytes INTEGER NOT NULL,
                start_epoch_ms INTEGER NOT NULL,
                duration_ms INTEGER NOT NULL,
                sequence_num INTEGER NOT NULL,
                checksum TEXT,
                status TEXT NOT NULL,
                retry_count INTEGER NOT NULL DEFAULT 0,
                last_error TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                uploaded_at INTEGER,
                verified_at INTEGER,
                deleted_at INTEGER
            );
            CREATE INDEX IF NOT EXISTS idx_outbox_status ON segment_outbox (status);
            CREATE INDEX IF NOT EXISTS idx_outbox_stream_seq ON segment_outbox (stream_id, sequence_num);
            "#,
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path: PathBuf::from(":memory:"),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Enqueue a newly discovered segment. Idempotent on file_path.
    pub fn enqueue_segment(&self, entry: &NewOutboxEntry) -> Result<Option<i64>> {
        let conn = self.conn.lock().unwrap();
        let now = now_epoch_ms();
        let rows = conn.execute(
            r#"
            INSERT INTO segment_outbox (
                stream_id, file_path, object_key, file_size_bytes,
                start_epoch_ms, duration_ms, sequence_num,
                status, retry_count, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', 0, ?8, ?8)
            ON CONFLICT(file_path) DO NOTHING
            "#,
            params![
                entry.stream_id,
                entry.file_path,
                entry.object_key,
                entry.file_size_bytes as i64,
                entry.start_epoch_ms,
                entry.duration_ms,
                entry.sequence_num,
                now,
            ],
        )?;

        if rows > 0 {
            Ok(Some(conn.last_insert_rowid()))
        } else {
            Ok(None)
        }
    }

    /// Query pending or failed_retry segments ready for upload.
    pub fn get_pending_uploads(&self, limit: usize) -> Result<Vec<OutboxEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, stream_id, file_path, object_key, file_size_bytes,
                   start_epoch_ms, duration_ms, sequence_num, checksum, status,
                   retry_count, last_error, created_at, updated_at,
                   uploaded_at, verified_at, deleted_at
            FROM segment_outbox
            WHERE status IN ('pending', 'failed_retry')
            ORDER BY sequence_num ASC, id ASC
            LIMIT ?1
            "#,
        )?;

        let entries = stmt
            .query_map(params![limit as i64], |row| {
                let status_str: String = row.get(9)?;
                Ok(OutboxEntry {
                    id: row.get(0)?,
                    stream_id: row.get(1)?,
                    file_path: row.get(2)?,
                    object_key: row.get(3)?,
                    file_size_bytes: row.get::<_, i64>(4)? as u64,
                    start_epoch_ms: row.get(5)?,
                    duration_ms: row.get(6)?,
                    sequence_num: row.get(7)?,
                    checksum: row.get(8)?,
                    status: OutboxStatus::from_str(&status_str),
                    retry_count: row.get::<_, i64>(10)? as u32,
                    last_error: row.get(11)?,
                    created_at: row.get(12)?,
                    updated_at: row.get(13)?,
                    uploaded_at: row.get(14)?,
                    verified_at: row.get(15)?,
                    deleted_at: row.get(16)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(entries)
    }

    /// Mark segment as currently uploading.
    pub fn mark_uploading(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let now = now_epoch_ms();
        conn.execute(
            "UPDATE segment_outbox SET status = 'uploading', updated_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        Ok(())
    }

    /// Mark segment as uploaded to R2 with checksum/ETag.
    pub fn mark_uploaded(&self, id: i64, checksum: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let now = now_epoch_ms();
        conn.execute(
            r#"
            UPDATE segment_outbox
            SET status = 'uploaded', checksum = ?1, uploaded_at = ?2, updated_at = ?2
            WHERE id = ?3
            "#,
            params![checksum, now, id],
        )?;
        Ok(())
    }

    /// Mark segment as verified in R2 storage.
    pub fn mark_verified(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let now = now_epoch_ms();
        conn.execute(
            r#"
            UPDATE segment_outbox
            SET status = 'verified', verified_at = ?1, updated_at = ?1
            WHERE id = ?2
            "#,
            params![now, id],
        )?;
        Ok(())
    }

    /// Mark segment local NVMe file as deleted.
    pub fn mark_local_deleted(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let now = now_epoch_ms();
        conn.execute(
            r#"
            UPDATE segment_outbox
            SET status = 'local_deleted', deleted_at = ?1, updated_at = ?1
            WHERE id = ?2
            "#,
            params![now, id],
        )?;
        Ok(())
    }

    /// Mark upload failed; retry or mark lost if max retries exceeded.
    pub fn mark_failed(&self, id: i64, error: &str, max_retries: u32) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let now = now_epoch_ms();
        conn.execute(
            r#"
            UPDATE segment_outbox
            SET retry_count = retry_count + 1,
                last_error = ?1,
                status = CASE WHEN retry_count + 1 >= ?2 THEN 'lost' ELSE 'failed_retry' END,
                updated_at = ?3
            WHERE id = ?4
            "#,
            params![error, max_retries as i64, now, id],
        )?;
        Ok(())
    }

    /// Get verified segments older than a given epoch ms that are eligible for local disk pruning.
    pub fn get_verified_for_cleanup(&self, older_than_epoch_ms: i64, limit: usize) -> Result<Vec<OutboxEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, stream_id, file_path, object_key, file_size_bytes,
                   start_epoch_ms, duration_ms, sequence_num, checksum, status,
                   retry_count, last_error, created_at, updated_at,
                   uploaded_at, verified_at, deleted_at
            FROM segment_outbox
            WHERE status = 'verified' AND start_epoch_ms <= ?1
            ORDER BY start_epoch_ms ASC
            LIMIT ?2
            "#,
        )?;

        let entries = stmt
            .query_map(params![older_than_epoch_ms, limit as i64], |row| {
                let status_str: String = row.get(9)?;
                Ok(OutboxEntry {
                    id: row.get(0)?,
                    stream_id: row.get(1)?,
                    file_path: row.get(2)?,
                    object_key: row.get(3)?,
                    file_size_bytes: row.get::<_, i64>(4)? as u64,
                    start_epoch_ms: row.get(5)?,
                    duration_ms: row.get(6)?,
                    sequence_num: row.get(7)?,
                    checksum: row.get(8)?,
                    status: OutboxStatus::from_str(&status_str),
                    retry_count: row.get::<_, i64>(10)? as u32,
                    last_error: row.get(11)?,
                    created_at: row.get(12)?,
                    updated_at: row.get(13)?,
                    uploaded_at: row.get(14)?,
                    verified_at: row.get(15)?,
                    deleted_at: row.get(16)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(entries)
    }

    /// Aggregate count by outbox status for monitoring and health.
    pub fn get_stats(&self) -> Result<OutboxStats> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT status, COUNT(*) FROM segment_outbox GROUP BY status")?;
        let rows = stmt.query_map([], |row| {
            let status: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((status, count as u64))
        })?;

        let mut stats = OutboxStats::default();
        for item in rows {
            let (status, count) = item?;
            match status.as_str() {
                "pending" => stats.pending = count,
                "uploading" => stats.uploading = count,
                "uploaded" => stats.uploaded = count,
                "verified" => stats.verified = count,
                "local_deleted" => stats.local_deleted = count,
                "failed_retry" => stats.failed_retry = count,
                "lost" => stats.lost = count,
                _ => {}
            }
        }
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_outbox_lifecycle() -> Result<()> {
        let db = OutboxDb::in_memory()?;

        let entry = NewOutboxEntry {
            stream_id: "stream-1".into(),
            file_path: "/mnt/nvme/recordings/stream-1/seg_0.ts".into(),
            object_key: "dvr/t1/stream-1/2026/10/11/12/0_0.ts".into(),
            file_size_bytes: 1_048_576,
            start_epoch_ms: 1_700_000_000,
            duration_ms: 4000,
            sequence_num: 0,
        };

        // 1. Enqueue
        let id_opt = db.enqueue_segment(&entry)?;
        assert!(id_opt.is_some());
        let id = id_opt.unwrap();

        // Idempotent enqueue should return None
        let dup = db.enqueue_segment(&entry)?;
        assert!(dup.is_none());

        // 2. Pending list
        let pending = db.get_pending_uploads(10)?;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, id);
        assert_eq!(pending[0].status, OutboxStatus::Pending);

        // 3. Mark uploading
        db.mark_uploading(id)?;
        let pending_after = db.get_pending_uploads(10)?;
        assert_eq!(pending_after.len(), 0);

        // 4. Mark uploaded
        db.mark_uploaded(id, "etag-12345")?;

        // 5. Mark verified
        db.mark_verified(id)?;

        // 6. Check cleanup eligibility
        let for_cleanup = db.get_verified_for_cleanup(1_700_001_000, 10)?;
        assert_eq!(for_cleanup.len(), 1);
        assert_eq!(for_cleanup[0].id, id);

        // 7. Mark deleted
        db.mark_local_deleted(id)?;

        let stats = db.get_stats()?;
        assert_eq!(stats.local_deleted, 1);
        assert_eq!(stats.pending, 0);

        Ok(())
    }

    #[test]
    fn test_retry_and_lost_transition() -> Result<()> {
        let db = OutboxDb::in_memory()?;
        let entry = NewOutboxEntry {
            stream_id: "s1".into(),
            file_path: "/path/seg1.ts".into(),
            object_key: "k1".into(),
            file_size_bytes: 500,
            start_epoch_ms: 1000,
            duration_ms: 4000,
            sequence_num: 1,
        };
        let id = db.enqueue_segment(&entry)?.unwrap();

        db.mark_uploading(id)?;
        db.mark_failed(id, "network error", 3)?;

        let pending = db.get_pending_uploads(10)?;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].retry_count, 1);
        assert_eq!(pending[0].status, OutboxStatus::FailedRetry);

        // Fail 2 more times to hit limit 3
        db.mark_uploading(id)?;
        db.mark_failed(id, "network error", 3)?;
        db.mark_uploading(id)?;
        db.mark_failed(id, "final error", 3)?;

        let stats = db.get_stats()?;
        assert_eq!(stats.lost, 1);
        assert_eq!(stats.failed_retry, 0);

        Ok(())
    }
}
