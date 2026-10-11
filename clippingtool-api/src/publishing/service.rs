//! Business logic for the publishing domain.

use sqlx::PgPool;

pub struct PublishingService {
    db: PgPool,
}

impl PublishingService {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
