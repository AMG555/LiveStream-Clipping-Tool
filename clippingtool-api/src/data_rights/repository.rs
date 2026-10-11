//! Data rights repository — database access layer.

use sqlx::PgPool;
use uuid::Uuid;

use crate::errors::{ApiResult, AppError};
use super::service::{DataRightType, DataRightsRequest};

/// Insert a new data rights request with status `submitted`.
pub async fn insert_request(
    db: &PgPool,
    user_id: Uuid,
    organization_id: Uuid,
    right_type: &DataRightType,
    description: Option<&str>,
) -> ApiResult<DataRightsRequest> {
    let request = sqlx::query_as!(
        DataRightsRequest,
        r#"
        INSERT INTO data_rights_requests (
            user_id, organization_id, right_type,
            status, description, submitted_at, updated_at
        )
        VALUES ($1, $2, $3, 'submitted', $4, NOW(), NOW())
        RETURNING
            id, user_id, organization_id,
            right_type, status, description,
            submitted_at, updated_at,
            resolved_at, resolution_note
        "#,
        user_id,
        organization_id,
        right_type.as_str(),
        description,
    )
    .fetch_one(db)
    .await
    .map_err(AppError::Database)?;

    Ok(request)
}

/// Return all requests for a user in an organization, newest first.
pub async fn list_requests(
    db: &PgPool,
    user_id: Uuid,
    organization_id: Uuid,
) -> ApiResult<Vec<DataRightsRequest>> {
    let requests = sqlx::query_as!(
        DataRightsRequest,
        r#"
        SELECT
            id, user_id, organization_id,
            right_type, status, description,
            submitted_at, updated_at,
            resolved_at, resolution_note
        FROM data_rights_requests
        WHERE user_id = $1 AND organization_id = $2
        ORDER BY submitted_at DESC
        "#,
        user_id,
        organization_id,
    )
    .fetch_all(db)
    .await
    .map_err(AppError::Database)?;

    Ok(requests)
}
