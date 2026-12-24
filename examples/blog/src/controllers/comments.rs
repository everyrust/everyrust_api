//! `/comments`. Everyone has their own, and can't see those of others.

use everyrust_api::prelude::*;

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
    Input(input): Input<CommentInput>,
) -> Result<(StatusCode, Json<Comment>)> {
    let comment = Comment::create(&ctx.db, (input, Comment::USER_ID.set(user.id))).await?;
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
    params(("id" = Uuid, Path)),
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
    Input(input): Input<CommentInput>,
) -> Result<Json<Comment>> {
    let comment = user.comments().find(&ctx.db, id).await?;
    Ok(Json(comment.update(&ctx.db, input).await?))
}

/// Delete a comment.
#[utoipa::path(
    delete, path = "/comments/{id}", tag = "comments",
    params(("id" = Uuid, Path)),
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
) -> Result<StatusCode> {
    user.comments()
        .find(&ctx.db, id)
        .await?
        .delete(&ctx.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
