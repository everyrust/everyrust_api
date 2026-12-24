use everyrust_api::{auth::new_token, chrono::Duration, prelude::*};

use super::User;

/// Someone who is signed in. The database has only a digest of the token.
#[derive(Clone, Model)]
pub struct Session {
    pub id: Uuid,
    #[belongs_to(User)]
    pub user_id: Uuid,
    pub token_digest: Vec<u8>,
    pub expires_at: DateTime<Utc>,
}

impl Session {
    /// Signs a user in, and returns the token.
    pub async fn start(tx: &mut Tx, user: &User, days: u32) -> Result<String> {
        // The old ones are of no use.
        user.sessions()
            .filter(Self::EXPIRES_AT.lt(Utc::now()))
            .delete_all(&mut *tx)
            .await?;
        let (token, digest) = new_token()?;
        let changes = (
            Self::USER_ID.set(user.id),
            Self::TOKEN_DIGEST.set(digest),
            Self::EXPIRES_AT.set(Utc::now() + Duration::days(days.into())),
        );
        Self::create(tx, changes).await?;
        Ok(token)
    }
}
