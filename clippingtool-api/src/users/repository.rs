//! Database queries for the users domain.

use sqlx::PgPool;

pub struct UsersRepository {
    db: PgPool,
}

impl UsersRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
