//! Database queries for the organizations domain.

use sqlx::PgPool;

pub struct OrganizationsRepository {
    db: PgPool,
}

impl OrganizationsRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }
}
