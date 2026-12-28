//! An app for the tests of the framework.
#![allow(dead_code)]

use everyrust_api::{
    Answer,
    axum::http::HeaderMap,
    changes::{Change, Changes, Feed, Kind, Merge, Since},
    prelude::*,
    sqlx::{self, migrate::Migrator},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::ToSchema;
use validator::Validate;

pub static MIGRATOR: Migrator = sqlx::migrate!("tests/migrations");

#[derive(Debug, Clone, PartialEq, Eq, Model)]
#[has_many(posts: Post)]
#[has_many(edited: Post = EDITOR_ID)]
pub struct User {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, Model)]
pub struct Post {
    pub id: Uuid,
    #[belongs_to(User)]
    pub user_id: Uuid,
    #[belongs_to(User)]
    pub editor_id: Option<Uuid>,
    pub title: String,
    pub subtitle: Option<String>,
    pub likes: i32,
    pub order: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, Validate, ToSchema, Changes)]
#[changes(Post)]
pub struct PostInput {
    #[validate(length(min = 1, max = 20))]
    pub title: String,
    pub subtitle: Option<String>,
}

pub struct TestApi;

impl App for TestApi {
    const NAME: &'static str = "test_api";

    fn routes() -> OpenApiRouter<Ctx> {
        OpenApiRouter::new()
            .routes(routes!(list, create))
            .routes(routes!(show))
            .routes(routes!(like))
            .routes(routes!(changes, change))
            .routes(routes!(broken))
            .routes(routes!(panics))
            .merge(
                RateLimit::per_minute("strict", 2).on(OpenApiRouter::new().routes(routes!(strict))),
            )
    }

    fn migrator() -> &'static Migrator {
        &MIGRATOR
    }
}

#[utoipa::path(get, path = "/posts", params(Page), responses((status = 200, body = Paged<Post>)))]
async fn list(State(db): State<Db>, page: Page) -> Result<Json<Paged<Post>>> {
    Ok(Json(Post::query().page(&db, page).await?))
}

#[utoipa::path(post, path = "/posts", request_body = PostInput, params(IdempotencyKey), responses((status = 201, body = Post)))]
async fn create(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    key: IdempotencyKey,
    Input(input): Input<PostInput>,
) -> Result<(StatusCode, Json<Answer>)> {
    let name = everyrust_api::auth::bearer(&headers).ok_or(Error::Unauthorized)?;
    let user = User::query()
        .filter(User::NAME.eq(name))
        .one(&ctx.db)
        .await?;
    let post = once!(ctx.db, key.of(user.id), async |tx| {
        let new = (input.clone(), Post::USER_ID.set(user.id));
        Post::create(&mut *tx, new).await
    })?;
    Ok((StatusCode::CREATED, Json(post)))
}

#[utoipa::path(get, path = "/posts/{id}", params(("id" = Uuid, Path)), responses((status = 200, body = Post)))]
async fn show(State(db): State<Db>, Id(id): Id) -> Result<Json<Post>> {
    Ok(Json(Post::find(&db, id).await?))
}

/// Reads and then writes, which is only right in a transaction.
#[utoipa::path(post, path = "/posts/{id}/like", params(("id" = Uuid, Path)), responses((status = 200, body = Post)))]
async fn like(State(ctx): State<Ctx>, Id(id): Id) -> Result<Json<Post>> {
    let post = transaction!(ctx.db, async |tx| {
        let post = Post::find(&mut *tx, id).await?;
        post.update(&mut *tx, Post::LIKES.set(post.likes + 1)).await
    })?;
    Ok(Json(post))
}

#[utoipa::path(get, path = "/broken", responses((status = 500)))]
async fn broken(State(db): State<Db>) -> Result<()> {
    sqlx::query("SELECT secret_column FROM posts")
        .execute(&db)
        .await?;
    Ok(())
}

#[utoipa::path(get, path = "/panics", responses((status = 500)))]
async fn panics() {
    panic!("a secret reason");
}

#[utoipa::path(get, path = "/strict", responses((status = 200)))]
async fn strict() {}

pub const CHANGES: Changes = Changes::new(&[
    Kind::new("product"),
    Kind::new("bill"),
    Kind::new("game").merge(highest),
    Kind::new("tally").merge(only_count),
]);

/// Gives only `count`. The other fields stay as they are.
fn only_count(merge: Merge) -> Map<String, Value> {
    let mut newest = merge.newest;
    let count = newest.remove("count").unwrap_or_default();
    Map::from_iter([("count".to_owned(), count)])
}

/// The highest score stays. The other fields are the newest.
fn highest(merge: Merge) -> Map<String, Value> {
    let mut fields = merge.newest;
    let score = |fields: &Map<String, Value>| fields.get("score").and_then(Value::as_i64);
    if let Some(best) = score(merge.stored).max(score(merge.sent)) {
        fields.insert("score".to_owned(), best.into());
    }
    fields
}

/// The user whose name is the token.
async fn user(db: &Db, headers: &HeaderMap) -> Result<User> {
    let name = everyrust_api::auth::bearer(headers).ok_or(Error::Unauthorized)?;
    User::query().filter(User::NAME.eq(name)).one(db).await
}

#[utoipa::path(get, path = "/changes", params(Since), responses((status = 200, body = Feed)))]
async fn changes(State(ctx): State<Ctx>, headers: HeaderMap, since: Since) -> Result<Json<Feed>> {
    let user = user(&ctx.db, &headers).await?;
    Ok(Json(CHANGES.since(&ctx.db, user.id, &since).await?))
}

#[utoipa::path(post, path = "/changes", request_body = Change, params(IdempotencyKey), responses((status = 200)))]
async fn change(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    key: IdempotencyKey,
    Json(change): Json<Change>,
) -> Result<Json<Answer>> {
    let user = user(&ctx.db, &headers).await?;
    let row = once!(ctx.db, key.of(user.id), async |tx| {
        CHANGES.apply(&mut *tx, user.id, &change).await
    })?;
    Ok(Json(row))
}
