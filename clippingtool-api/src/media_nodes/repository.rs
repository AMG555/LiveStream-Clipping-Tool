//! Database queries for the media_nodes domain.

use sqlx::PgPool;

pub struct MediaNodesRepository {
    db: PgPool,
}

impl MediaNodesRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
