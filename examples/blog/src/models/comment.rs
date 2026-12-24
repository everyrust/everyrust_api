use everyrust_api::prelude::*;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

#[derive(Debug, Clone, Serialize, ToSchema, Model)]
pub struct Comment {
    pub id: Uuid,
    pub body: String,
    #[belongs_to(super::Post)]
    pub post_id: Uuid,
    #[belongs_to(super::User)]
    pub user_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What a client can send to create or to change a comment.
#[derive(Debug, Clone, Deserialize, Validate, ToSchema, Changes)]
#[changes(Comment)]
pub struct CommentInput {
    #[validate(length(min = 1, max = 50000))]
    pub body: String,
    pub post_id: Uuid,
}
