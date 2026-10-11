//! Database queries for the jobs domain.

use sqlx::PgPool;

pub struct JobsRepository {
    db: PgPool,
}

impl JobsRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
