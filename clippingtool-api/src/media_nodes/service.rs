//! Business logic for the media_nodes domain.

use sqlx::PgPool;

pub struct MediaNodesService {
    db: PgPool,
}

impl MediaNodesService {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
