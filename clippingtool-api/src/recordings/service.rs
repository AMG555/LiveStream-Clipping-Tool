//! Business logic for the recordings domain.

use sqlx::PgPool;

pub struct RecordingsService {
    db: PgPool,
}

impl RecordingsService {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
