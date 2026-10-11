//! Database queries for the streams domain.

use sqlx::PgPool;

pub struct StreamsRepository {
    db: PgPool,
}

impl StreamsRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
