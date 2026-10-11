//! Database queries for the destinations domain.

use sqlx::PgPool;

pub struct DestinationsRepository {
    db: PgPool,
}

impl DestinationsRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
