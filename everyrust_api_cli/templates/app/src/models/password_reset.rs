use everyrust_api::{auth::new_token, chrono::Duration, prelude::*};

use super::User;

/// A mail to choose a new password. The database has only a digest of the token.
#[derive(Clone, Model)]
pub struct PasswordReset {
    pub id: Uuid,
    #[belongs_to(User)]
    pub user_id: Uuid,
    pub token_digest: Vec<u8>,
    pub expires_at: DateTime<Utc>,
}

impl PasswordReset {
    /// Returns the token for the mail. Only the last mail works.
    pub async fn start(tx: &mut Tx, user: &User, time: Duration) -> Result<String> {
        let (token, digest) = new_token()?;
        Self::query()
            .filter(Self::USER_ID.eq(user.id))
            .delete_all(&mut *tx)
            .await?;
        let changes = (
            Self::USER_ID.set(user.id),
            Self::TOKEN_DIGEST.set(digest),
            Self::EXPIRES_AT.set(Utc::now() + time),
        );
        Self::create(tx, changes).await?;
        Ok(token)
    }
}
