//! Business logic for the jobs domain.

use sqlx::PgPool;

pub struct JobsService {
    db: PgPool,
}

impl JobsService {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
