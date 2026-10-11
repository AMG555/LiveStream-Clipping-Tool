//! Database queries for the assets domain.

use sqlx::PgPool;

pub struct AssetsRepository {
    db: PgPool,
}

impl AssetsRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
