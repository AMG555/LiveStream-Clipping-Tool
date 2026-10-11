//! Database queries for the clips domain.

use sqlx::PgPool;

pub struct ClipsRepository {
    db: PgPool,
}

impl ClipsRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
