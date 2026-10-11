//! Business logic for the assets domain.

use sqlx::PgPool;

pub struct AssetsService {
    db: PgPool,
}

impl AssetsService {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
