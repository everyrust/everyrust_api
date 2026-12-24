use everyrust_api::prelude::*;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

#[derive(Debug, Clone, Serialize, ToSchema, Model)]
#[has_many(comments: super::Comment)]
pub struct Post {
    pub id: Uuid,
    pub title: String,
    pub body: String,
    pub published: bool,
    #[belongs_to(super::User)]
    pub user_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What a client can send to create or to change a post.
#[derive(Debug, Clone, Deserialize, Validate, ToSchema, Changes)]
#[changes(Post)]
pub struct PostInput {
    #[validate(length(min = 1, max = 255))]
    pub title: String,
    #[validate(length(min = 1, max = 50000))]
    pub body: String,
    pub published: bool,
}
