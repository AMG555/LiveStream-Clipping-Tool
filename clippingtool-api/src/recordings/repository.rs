//! Database queries for the recordings domain.

use sqlx::PgPool;

pub struct RecordingsRepository {
    db: PgPool,
}

impl RecordingsRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
