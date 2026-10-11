//! Database queries for the notifications domain.

use sqlx::PgPool;

pub struct NotificationsRepository {
    db: PgPool,
}

impl NotificationsRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
