use everyrust_api::{orm::Executor, prelude::*};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

#[derive(Debug, Clone, Serialize, ToSchema, Model)]
#[has_many(sessions: super::Session)]
#[has_many(posts: super::Post)]
#[has_many(comments: super::Comment)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    #[serde(skip)]
    pub password_hash: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Deserialize, Validate, ToSchema)]
pub struct Credentials {
    #[validate(email, length(max = 254))]
    pub email: String,
    #[validate(length(min = 10, max = 128))]
    pub password: String,
}

/// An address has one account, however it is written.
pub fn clean_email(email: &str) -> String {
    email.trim().to_lowercase()
}

impl User {
    pub async fn register<'e>(
        db: impl Executor<'e>,
        email: &str,
        password_hash: String,
    ) -> Result<Self> {
        let changes = (
            Self::EMAIL.set(clean_email(email)),
            Self::PASSWORD_HASH.set(password_hash),
        );
        Self::create(db, changes).await
    }
}
