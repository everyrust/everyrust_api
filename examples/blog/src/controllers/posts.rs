//! `/posts`. Everyone has their own, and can't see those of others.

use everyrust_api::{Answer, prelude::*};

use crate::{
    auth::CurrentUser,
    models::{Post, PostInput},
};

pub fn routes() -> OpenApiRouter<Ctx> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(show, update, delete))
}

/// List the posts, newest first.
#[utoipa::path(
    get, path = "/posts", tag = "posts",
    params(Page),
    responses(
        (status = 200, body = Paged<Post>),
        (status = 401, body = Problem),
    ),
    security(("token" = [])),
)]
async fn list(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    page: Page,
) -> Result<Json<Paged<Post>>> {
    let posts = user
        .posts()
        .order_by(Post::CREATED_AT.desc())
        .page(&ctx.db, page)
        .await?;
    Ok(Json(posts))
}

/// Create a post.
#[utoipa::path(
    post, path = "/posts", tag = "posts",
    params(IdempotencyKey),
    request_body = PostInput,
    responses(
        (status = 201, body = Post),
        (status = 401, body = Problem),
        (status = 422, body = Problem),
    ),
    security(("token" = [])),
)]
async fn create(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    key: IdempotencyKey,
    Input(input): Input<PostInput>,
) -> Result<(StatusCode, Json<Answer>)> {
    let post = once!(ctx.db, key.of(user.id), async |tx| {
        let new = (input.clone(), Post::USER_ID.set(user.id));
        Post::create(&mut *tx, new).await
    })?;
    Ok((StatusCode::CREATED, Json(post)))
}

/// Show a post.
#[utoipa::path(
    get, path = "/posts/{id}", tag = "posts",
    params(("id" = Uuid, Path)),
    responses(
        (status = 200, body = Post),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
    ),
    security(("token" = [])),
)]
async fn show(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    Id(id): Id,
) -> Result<Json<Post>> {
    Ok(Json(user.posts().find(&ctx.db, id).await?))
}

/// Replace a post.
#[utoipa::path(
    put, path = "/posts/{id}", tag = "posts",
    params(("id" = Uuid, Path), IdempotencyKey),
    request_body = PostInput,
    responses(
        (status = 200, body = Post),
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
    Input(input): Input<PostInput>,
) -> Result<Json<Answer>> {
    let post = once!(ctx.db, key.of(user.id), async |tx| {
        let post = user.posts().find(&mut *tx, id).await?;
        post.update(&mut *tx, input.clone()).await
    })?;
    Ok(Json(post))
}

/// Delete a post.
#[utoipa::path(
    delete, path = "/posts/{id}", tag = "posts",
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
        user.posts()
            .find(&mut *tx, id)
            .await?
            .delete(&mut *tx)
            .await
    })?;
    Ok(StatusCode::NO_CONTENT)
}
