mod common;

use common::MIGRATOR;
use everyrust_api::{Console, prelude::*, sqlx};
use serde_json::Value;

#[sqlx::test(migrator = "MIGRATOR")]
async fn looks_and_changes(db: Db) {
    let console = Console::new(db, true);
    let run = async |line: &str| console.execute(line).await.unwrap();

    let tables = "IdempotencyKey\nPost\nSyncedRow\nSyncedVersion\nUser";
    assert_eq!(run("tables").await, tables);
    assert!(run("Post").await.contains("likes: int4"));
    assert_eq!(run("User.all").await, "nothing");

    let user = run(r#"User.create(name: "O'Hara", password_hash: "abc")"#).await;
    let user: Value = serde_json::from_str(&user).unwrap();
    assert_eq!(user["password_hash"], "[hidden]");
    let id = user["id"].as_str().unwrap();

    run(&format!(
        r#"Post.create(user_id: "{id}", title: "Hi", likes: 3)"#
    ))
    .await;
    assert_eq!(run("Post.where(likes: 3, subtitle: null).count").await, "1");
    assert_eq!(run("Post.where(likes: 4).count").await, "0");
    let post: Value = serde_json::from_str(&run("Post.last").await).unwrap();
    let id = post["id"].as_str().unwrap();
    let changed = run(&format!(r#"Post.update("{id}", title: "Hello")"#)).await;
    assert!(changed.contains("Hello"));
    assert!(
        run("sql SELECT count(*) FROM posts")
            .await
            .contains("\"count\": 1")
    );
    run(&format!(r#"Post.delete("{id}")"#)).await;
    assert_eq!(run("Post.count").await, "0");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn is_careful(db: Db) {
    let console = Console::new(db.clone(), true);
    for line in [
        "Nothing.all",
        "Post.where(nothing: 1)",
        r#"User.create(name") SELECT 1 --: 1)"#,
        "Post.explode",
        r#"Post.delete("018f0000-0000-7000-8000-000000000000")"#,
    ] {
        assert!(console.execute(line).await.is_err(), "{line}");
    }
    let reader = Console::new(db, false);
    assert_eq!(reader.execute("User.count").await.unwrap(), "0");
    assert!(reader.execute(r#"User.create(name: "x")"#).await.is_err());
    assert!(reader.execute("sql DELETE FROM users").await.is_err());
}
