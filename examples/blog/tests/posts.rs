mod common;

use common::{app, sign_up};
use everyrust_api::orm::Db;
use serde_json::{Value, json};

fn input() -> Value {
    json!({ "title": "Example", "body": "A longer example", "published": true, })
}

#[sqlx::test]
async fn creates_shows_changes_and_deletes(db: Db) {
    let app = app(db);
    let app = sign_up(&app, "ann@example.com").await;
    let made = app.post("/posts", input()).await.assert_status(201);
    let path = format!("/posts/{}", made.value()["id"].as_str().unwrap());

    let shown = app.get(&path).await.assert_status(200);
    assert_eq!(shown.value(), made.value());
    let list = app.get("/posts").await.assert_status(200).value();
    assert_eq!(list["total"], 1);

    app.put(&path, input()).await.assert_status(200);
    app.delete(&path).await.assert_status(204);
    app.get(&path).await.assert_status(404);
}

#[sqlx::test]
async fn is_done_only_once_for_each_key(db: Db) {
    let app = app(db);
    let app = sign_up(&app, "ann@example.com").await;
    let again = app.key("a random text");
    let made = again.post("/posts", input()).await.assert_status(201);
    let same = again.post("/posts", input()).await.assert_status(201);
    assert_eq!(same.value(), made.value());
    assert_eq!(app.get("/posts").await.value()["total"], 1);
}

#[sqlx::test]
async fn others_can_not_reach_it(db: Db) {
    let app = app(db);
    let ann = sign_up(&app, "ann@example.com").await;
    let bob = sign_up(&app, "bob@example.com").await;
    let made = ann.post("/posts", input()).await.assert_status(201);
    let path = format!("/posts/{}", made.value()["id"].as_str().unwrap());

    bob.get(&path).await.assert_status(404);
    bob.put(&path, input()).await.assert_status(404);
    bob.delete(&path).await.assert_status(404);
    assert_eq!(bob.get("/posts").await.value()["total"], 0);
    ann.get(&path).await.assert_status(200);
}

#[sqlx::test]
async fn needs_a_token(db: Db) {
    app(db).get("/posts").await.assert_status(401);
}
