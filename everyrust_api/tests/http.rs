mod common;

use common::{MIGRATOR, Post, TestApi, User};
use everyrust_api::{
    Problem,
    axum::{extract::FromRequestParts, http::Request},
    prelude::*,
    sqlx,
    testing::TestApp,
};
use serde_json::json;

#[sqlx::test(migrator = "MIGRATOR")]
async fn creates_and_lists(db: Db) {
    User::create(&db, User::NAME.set("ann")).await.unwrap();
    let app = TestApp::new::<TestApi>(db).token("ann");
    let post: Post = app
        .post("/posts", json!({ "title": "Hi" }))
        .await
        .assert_status(201)
        .json();
    let shown: Post = app.get(&format!("/posts/{}", post.id)).await.json();
    assert_eq!(shown, post);
    let page: Paged<Post> = app.get("/posts?per_page=1").await.json();
    assert_eq!((page.data.len(), page.total), (1, 1));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn every_error_is_a_problem(db: Db) {
    let app = TestApp::new::<TestApi>(db);
    let problem = |response: everyrust_api::testing::TestResponse| {
        assert_eq!(response.headers["content-type"], "application/problem+json");
        response.json::<Problem>()
    };

    let long = app.post("/posts", json!({ "title": "x".repeat(21) })).await;
    let invalid = problem(long.assert_status(422));
    assert_eq!(invalid.errors[0].field, "title");
    assert_eq!(invalid.errors[0].message, "needs 1 to 20 characters");

    problem(
        app.post("/posts", json!({ "title": 1 }))
            .await
            .assert_status(422),
    );
    problem(
        app.post("/posts", json!({ "title": "x" }))
            .await
            .assert_status(401),
    );
    problem(app.get("/posts?page=x").await.assert_status(400));
    problem(app.get("/posts/not-an-id").await.assert_status(404));
    problem(app.get("/nowhere").await.assert_status(404));
    problem(app.delete("/posts").await.assert_status(405));
    let big = json!({ "title": "x".repeat(2_000_000) });
    problem(app.post("/posts", big).await.assert_status(413));

    // The reason is only in the log.
    for path in ["/broken", "/panics"] {
        let problem = problem(app.get(path).await.assert_status(500));
        assert!(!problem.detail.contains("secret"));
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn limits_requests(db: Db) {
    let app = TestApp::with::<TestApi>(db, |config| config.rate_limit.per_minute = 5);
    // A minute can start between two requests, so this can take one round more.
    let mut calls = 0;
    let limited = loop {
        let response = app.get("/strict").await;
        calls += 1;
        if response.status == 429 {
            break response;
        }
        assert!(calls < 6, "there is no limit");
    };
    assert!(calls >= 3);
    assert!(limited.headers.contains_key("retry-after"));

    let mut calls = 0;
    while app.get("/posts").await.status != 429 {
        calls += 1;
        assert!(calls < 12, "there is no limit for the whole app");
    }
    app.get("/health/live").await.assert_status(204);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn answers_have_safe_headers(db: Db) {
    let app = TestApp::with::<TestApi>(db, |config| {
        config.server.cors_origins = vec!["https://example.com".to_owned()];
    });
    let response = app.get("/health/ready").await.assert_status(204);
    assert_eq!(response.headers["x-content-type-options"], "nosniff");
    assert_eq!(response.headers["cache-control"], "no-store");
    assert!(response.headers.contains_key("x-request-id"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn describes_itself(db: Db) {
    let app = TestApp::new::<TestApi>(db);
    let api = app.get("/openapi.json").await.assert_status(200).value();
    assert!(api["paths"]["/posts"]["post"].is_object());
    assert_eq!(
        api["components"]["securitySchemes"]["token"]["scheme"],
        "bearer"
    );

    let yaml = app.get("/openapi.yaml").await.assert_status(200);
    assert_eq!(yaml.headers["content-type"], "application/yaml");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn requests_at_once_do_not_lose_changes(db: Db) {
    User::create(&db, User::NAME.set("ann")).await.unwrap();
    let app = TestApp::new::<TestApi>(db).token("ann");
    let made = app.post("/posts", json!({ "title": "Hi" })).await;
    let path = format!("/posts/{}", made.json::<Post>().id);
    let like = format!("{path}/like");
    let like = async || app.post(&like, ()).await.assert_status(200);
    tokio::join!(like(), like(), like(), like(), like());
    assert_eq!(app.get(&path).await.json::<Post>().likes, 5);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_same_key_does_it_once(db: Db) {
    for name in ["ann", "bob"] {
        User::create(&db, User::NAME.set(name)).await.unwrap();
    }
    let app = TestApp::new::<TestApi>(db.clone());
    let ann = app.token("ann").key("k");
    let hi = json!({ "title": "Hi" });
    let first = ann.post("/posts", &hi).await.assert_status(201);
    let again = ann.post("/posts", &hi).await.assert_status(201);
    assert_eq!(again.body, first.body);
    assert_eq!(Post::query().count(&db).await.unwrap(), 1);

    // Another user can use the same key, and doesn't see the answer of the first.
    let bob = app.token("bob").key("k").post("/posts", &hi).await;
    assert_ne!(bob.assert_status(201).body, first.body);
    // Without a key, everything is new.
    for _ in 0..2 {
        let post = app.token("ann").post("/posts", &hi).await;
        post.assert_status(201);
    }
    assert_eq!(Post::query().count(&db).await.unwrap(), 4);

    for key in ["", &"x".repeat(256)] {
        let bad = app.token("ann").key(key).post("/posts", &hi).await;
        bad.assert_status(400);
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_same_key_at_once_does_it_once(db: Db) {
    User::create(&db, User::NAME.set("ann")).await.unwrap();
    let app = TestApp::new::<TestApi>(db.clone()).token("ann").key("k");
    let post = async || {
        let post = app.post("/posts", json!({ "title": "Hi" })).await;
        post.assert_status(201).body
    };
    let (a, b, c, d) = tokio::join!(post(), post(), post(), post());
    assert!(a == b && b == c && c == d);
    assert_eq!(Post::query().count(&db).await.unwrap(), 1);
}

/// The key of a request to `path`.
async fn sent(key: &str, path: &str) -> IdempotencyKey {
    let request = Request::post(path).header("Idempotency-Key", key);
    let (mut parts, ()) = request.body(()).unwrap().into_parts();
    IdempotencyKey::from_request_parts(&mut parts, &())
        .await
        .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn different_keys_are_not_in_conflict(db: Db) {
    let runs = std::sync::atomic::AtomicU32::new(0);
    let post = async |key: usize| {
        let key = sent(&key.to_string(), "/a").await;
        once!(db, key.of_anyone(), async |tx| {
            runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            User::create(&mut *tx, User::NAME.set(Uuid::now_v7().to_string())).await?;
            // The others are busy too.
            sqlx::query("SELECT pg_sleep(0.05)")
                .execute(&mut *tx)
                .await?;
            Ok(())
        })
        .unwrap();
    };
    tokio::join!(post(1), post(2), post(3), post(4), post(5), post(6));
    // None had to run again.
    assert_eq!(runs.into_inner(), 6);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_key_is_only_kept_if_the_work_was_done(db: Db) {
    let refused = once!(db, sent("k", "/a").await.of_anyone(), async |tx| {
        User::create(&mut *tx, User::NAME.set("ann")).await?;
        Err::<(), _>(Error::Forbidden)
    });
    assert_eq!(refused.unwrap_err().status(), 403);
    assert_eq!(User::query().count(&db).await.unwrap(), 0);

    for is_new in [true, false] {
        let done = once!(db, sent("k", "/a").await.of_anyone(), async |tx| {
            User::create(&mut *tx, User::NAME.set("ann")).await?;
            Ok("done")
        })
        .unwrap();
        assert_eq!(done.is_new(), is_new);
        assert_eq!(serde_json::to_string(&done).unwrap(), "\"done\"");
    }
    let other = once!(db, sent("k", "/b").await.of_anyone(), async |_tx| Ok(()));
    assert_eq!(other.unwrap_err().status(), 422);
}
