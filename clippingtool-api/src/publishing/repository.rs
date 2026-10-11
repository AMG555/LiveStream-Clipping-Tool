//! Database queries for the publishing domain.

use sqlx::PgPool;

pub struct PublishingRepository {
    db: PgPool,
}

impl PublishingRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
