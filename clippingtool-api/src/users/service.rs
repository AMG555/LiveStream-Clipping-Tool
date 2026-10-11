//! Business logic for the users domain.

use sqlx::PgPool;

pub struct UsersService {
    db: PgPool,
}

impl UsersService {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
