//! `/comments`. Everyone has their own, and can't see those of others.

use everyrust_api::{Answer, prelude::*};

use crate::{
    auth::CurrentUser,
    models::{Comment, CommentInput},
};

pub fn routes() -> OpenApiRouter<Ctx> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(show, update, delete))
}

/// List the comments, newest first.
#[utoipa::path(
    get, path = "/comments", tag = "comments",
    params(Page),
    responses(
        (status = 200, body = Paged<Comment>),
        (status = 401, body = Problem),
    ),
    security(("token" = [])),
)]
async fn list(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    page: Page,
) -> Result<Json<Paged<Comment>>> {
    let comments = user
        .comments()
        .order_by(Comment::CREATED_AT.desc())
        .page(&ctx.db, page)
        .await?;
    Ok(Json(comments))
}

/// Create a comment.
#[utoipa::path(
    post, path = "/comments", tag = "comments",
    params(IdempotencyKey),
    request_body = CommentInput,
    responses(
        (status = 201, body = Comment),
        (status = 401, body = Problem),
        (status = 422, body = Problem),
    ),
    security(("token" = [])),
)]
async fn create(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    key: IdempotencyKey,
    Input(input): Input<CommentInput>,
) -> Result<(StatusCode, Json<Answer>)> {
    let comment = once!(ctx.db, key.of(user.id), async |tx| {
        let new = (input.clone(), Comment::USER_ID.set(user.id));
        Comment::create(&mut *tx, new).await
    })?;
    Ok((StatusCode::CREATED, Json(comment)))
}

/// Show a comment.
#[utoipa::path(
    get, path = "/comments/{id}", tag = "comments",
    params(("id" = Uuid, Path)),
    responses(
        (status = 200, body = Comment),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
    ),
    security(("token" = [])),
)]
async fn show(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    Id(id): Id,
) -> Result<Json<Comment>> {
    Ok(Json(user.comments().find(&ctx.db, id).await?))
}

/// Replace a comment.
#[utoipa::path(
    put, path = "/comments/{id}", tag = "comments",
    params(("id" = Uuid, Path), IdempotencyKey),
    request_body = CommentInput,
    responses(
        (status = 200, body = Comment),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    ),
    security(("token" = [])),
)]
async fn update(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    Id(id): Id,
    key: IdempotencyKey,
    Input(input): Input<CommentInput>,
) -> Result<Json<Answer>> {
    let comment = once!(ctx.db, key.of(user.id), async |tx| {
        let comment = user.comments().find(&mut *tx, id).await?;
        comment.update(&mut *tx, input.clone()).await
    })?;
    Ok(Json(comment))
}

/// Delete a comment.
#[utoipa::path(
    delete, path = "/comments/{id}", tag = "comments",
    params(("id" = Uuid, Path), IdempotencyKey),
    responses(
        (status = 204),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
    ),
    security(("token" = [])),
)]
async fn delete(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    Id(id): Id,
    key: IdempotencyKey,
) -> Result<StatusCode> {
    once!(ctx.db, key.of(user.id), async |tx| {
        user.comments()
            .find(&mut *tx, id)
            .await?
            .delete(&mut *tx)
            .await
    })?;
    Ok(StatusCode::NO_CONTENT)
}
