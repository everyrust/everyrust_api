//! Who sent a request.

use everyrust_api::{
    auth::{bearer, digest},
    axum::{extract::FromRequestParts, http::request::Parts},
    prelude::*,
};

use crate::models::{Session, User};

/// The user of the token in the request. Without a valid one, the handler doesn't run.
///
/// ```ignore
/// async fn show(CurrentUser(user): CurrentUser) -> Json<User> { … }
/// ```
pub struct CurrentUser(pub User);

impl FromRequestParts<Ctx> for CurrentUser {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, ctx: &Ctx) -> Result<Self> {
        let token = bearer(&parts.headers).ok_or(Error::Unauthorized)?;
        let session = Session::query()
            .filter(Session::TOKEN_DIGEST.eq(digest(token)))
            .filter(Session::EXPIRES_AT.gt(Utc::now()))
            .first(&ctx.db)
            .await?
            .ok_or(Error::Unauthorized)?;
        Ok(Self(session.user(&ctx.db).await?))
    }
}
