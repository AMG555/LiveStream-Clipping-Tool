//! Business logic for the notifications domain.

use sqlx::PgPool;

pub struct NotificationsService {
    db: PgPool,
}

impl NotificationsService {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
