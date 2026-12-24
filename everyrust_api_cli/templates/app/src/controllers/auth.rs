//! `/auth`: accounts, and signing in and out.

use everyrust_api::{
    auth::{bearer, digest, hash_password, verify_password},
    axum::http::HeaderMap,
    chrono::Duration,
    prelude::*,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

use crate::{
    auth::CurrentUser,
    mails,
    models::{Credentials, PasswordReset, Session, User, clean_email},
};

const RESET_MINUTES: i64 = 30;

pub fn routes() -> OpenApiRouter<Ctx> {
    // Here someone could try many passwords, or send many mails.
    let limited = OpenApiRouter::new()
        .routes(routes!(register))
        .routes(routes!(login))
        .routes(routes!(forgot))
        .routes(routes!(reset));
    OpenApiRouter::new()
        .merge(RateLimit::per_minute("auth", 10).on(limited))
        .routes(routes!(logout))
        .routes(routes!(me))
}

#[derive(Serialize, ToSchema)]
struct SignedIn {
    /// Send it with each request: `Authorization: Bearer …`.
    token: String,
    user: User,
}

impl SignedIn {
    async fn new(tx: &mut Tx, user: User, days: u32) -> Result<Self> {
        let token = Session::start(tx, &user, days).await?;
        Ok(Self { token, user })
    }
}

/// Create an account, and sign in.
#[utoipa::path(
    post, path = "/auth/register", tag = "auth",
    request_body = Credentials,
    responses(
        (status = 201, body = SignedIn),
        (status = 409, body = Problem, description = "The address has an account"),
        (status = 422, body = Problem),
    ),
)]
async fn register(
    State(ctx): State<Ctx>,
    Input(input): Input<Credentials>,
) -> Result<(StatusCode, Json<SignedIn>)> {
    // This is slow, so it is not in the transaction.
    let password_hash = hash_password(input.password).await?;
    let days = ctx.config.auth.session_days;
    let signed_in = transaction!(ctx.db, async |tx| {
        let user = User::register(&mut *tx, &input.email, password_hash.clone()).await?;
        SignedIn::new(tx, user, days).await
    })?;
    Ok((StatusCode::CREATED, Json(signed_in)))
}

/// Sign in.
#[utoipa::path(
    post, path = "/auth/login", tag = "auth",
    request_body = Login,
    responses((status = 200, body = SignedIn), (status = 401, body = Problem)),
)]
async fn login(
    State(ctx): State<Ctx>,
    Input(input): Input<Login>,
) -> Result<Json<SignedIn>> {
    let user = User::query()
        .filter(User::EMAIL.eq(clean_email(&input.email)))
        .first(&ctx.db)
        .await?;
    // Also without a user, so that it takes as long.
    let hash = user.as_ref().map(|user| user.password_hash.clone());
    let is_right = verify_password(input.password, hash).await?;
    let Some(user) = user.filter(|_| is_right) else {
        return Err(Error::Status(
            StatusCode::UNAUTHORIZED,
            "the address or the password is wrong".to_owned(),
        ));
    };
    let days = ctx.config.auth.session_days;
    let signed_in = transaction!(ctx.db, async |tx| {
        SignedIn::new(tx, user.clone(), days).await
    })?;
    Ok(Json(signed_in))
}

#[derive(Deserialize, Validate, ToSchema)]
struct Login {
    email: String,
    #[validate(length(max = 128))]
    password: String,
}

/// Sign out. The token doesn't work any more.
#[utoipa::path(
    post, path = "/auth/logout", tag = "auth",
    responses((status = 204), (status = 401, body = Problem)),
    security(("token" = [])),
)]
async fn logout(
    State(ctx): State<Ctx>,
    CurrentUser(_user): CurrentUser,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let token = bearer(&headers).ok_or(Error::Unauthorized)?;
    Session::query()
        .filter(Session::TOKEN_DIGEST.eq(digest(token)))
        .delete_all(&ctx.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The user who is signed in.
#[utoipa::path(
    get, path = "/auth/me", tag = "auth",
    responses((status = 200, body = User), (status = 401, body = Problem)),
    security(("token" = [])),
)]
async fn me(CurrentUser(user): CurrentUser) -> Json<User> {
    Json(user)
}

#[derive(Deserialize, Validate, ToSchema)]
struct Forgot {
    #[validate(email)]
    email: String,
}

/// Send a mail with a link to choose a new password.
///
/// The answer is the same if nobody has this address.
#[utoipa::path(
    post, path = "/auth/password/forgot", tag = "auth",
    request_body = Forgot,
    responses((status = 202), (status = 422, body = Problem)),
)]
async fn forgot(State(ctx): State<Ctx>, Input(input): Input<Forgot>) -> StatusCode {
    let tasks = ctx.tasks.clone();
    // After the answer, so that its time doesn't say if there is an account.
    tasks.spawn(async move {
        if let Err(error) = send_reset(&ctx, &input.email).await {
            tracing::error!(%error, "could not start a password reset");
        }
    });
    StatusCode::ACCEPTED
}

async fn send_reset(ctx: &Ctx, email: &str) -> Result<()> {
    let user = User::query()
        .filter(User::EMAIL.eq(clean_email(email)))
        .first(&ctx.db)
        .await?;
    if let Some(user) = user {
        let token = transaction!(ctx.db, async |tx| {
            PasswordReset::start(tx, &user, Duration::minutes(RESET_MINUTES)).await
        })?;
        let link = format!("{}/reset-password?token={token}", ctx.config.server.url);
        ctx.mailer
            .send_later(mails::password_reset(&user, &link, RESET_MINUTES)?);
    }
    Ok(())
}

#[derive(Deserialize, Validate, ToSchema)]
struct Reset {
    /// From the link in the mail.
    token: String,
    #[validate(length(min = 10, max = 128))]
    password: String,
}

/// Choose a new password. This signs out everywhere.
#[utoipa::path(
    post, path = "/auth/password/reset", tag = "auth",
    request_body = Reset,
    responses((status = 204), (status = 422, body = Problem)),
)]
async fn reset(State(ctx): State<Ctx>, Input(input): Input<Reset>) -> Result<StatusCode> {
    let password_hash = hash_password(input.password).await?;
    transaction!(ctx.db, async |tx| {
        let reset = PasswordReset::query()
            .filter(PasswordReset::TOKEN_DIGEST.eq(digest(&input.token)))
            .filter(PasswordReset::EXPIRES_AT.gt(Utc::now()))
            .first(&mut *tx)
            .await?
            .ok_or_else(|| Error::field("token", "invalid", "is not valid any more"))?;
        let user = reset.user(&mut *tx).await?;
        reset.delete(&mut *tx).await?;
        user.update(&mut *tx, User::PASSWORD_HASH.set(password_hash.clone()))
            .await?;
        user.sessions().delete_all(&mut *tx).await?;
        Ok(())
    })?;
    Ok(StatusCode::NO_CONTENT)
}
