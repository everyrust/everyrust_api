mod common;

use blog::Api;
use common::{PASSWORD, app, sign_up};
use everyrust_api::{orm::Db, testing::TestApp};
use serde_json::json;

const EMAIL: &str = "ann@example.com";

#[sqlx::test]
async fn signs_up_in_and_out(db: Db) {
    let app = app(db);
    let ann = sign_up(&app, EMAIL).await;
    let me = ann.get("/auth/me").await.assert_status(200).value();
    assert_eq!(me["email"], EMAIL);
    assert!(me.get("password_hash").is_none());

    // The address can be written in another way.
    let body = json!({ "email": " Ann@Example.com", "password": PASSWORD });
    let answer = app.post("/auth/login", body).await.assert_status(200);
    let other_device = app.token(answer.value()["token"].as_str().unwrap());

    ann.post("/auth/logout", ()).await.assert_status(204);
    ann.get("/auth/me").await.assert_status(401);
    other_device.get("/auth/me").await.assert_status(200);
}

#[sqlx::test]
async fn refuses_what_is_wrong(db: Db) {
    let app = app(db);
    sign_up(&app, EMAIL).await;

    let again = json!({ "email": "ANN@example.com", "password": PASSWORD });
    app.post("/auth/register", again).await.assert_status(409);
    let weak = json!({ "email": "bob@example.com", "password": "short" });
    app.post("/auth/register", weak).await.assert_status(422);

    // The answer doesn't say which of both is wrong.
    let wrong = json!({ "email": EMAIL, "password": "wrong horse" });
    let nobody = json!({ "email": "bob@example.com", "password": PASSWORD });
    let wrong = app.post("/auth/login", wrong).await.assert_status(401);
    let nobody = app.post("/auth/login", nobody).await.assert_status(401);
    assert_eq!(wrong.body, nobody.body);

    app.get("/auth/me").await.assert_status(401);
    app.token("made-up")
        .get("/auth/me")
        .await
        .assert_status(401);
}

#[sqlx::test]
async fn a_session_ends(db: Db) {
    let app = app(db.clone());
    let ann = sign_up(&app, EMAIL).await;
    sqlx::query("UPDATE sessions SET expires_at = now()")
        .execute(&db)
        .await
        .unwrap();
    ann.get("/auth/me").await.assert_status(401);
}

#[sqlx::test]
async fn chooses_a_new_password(db: Db) {
    let app = app(db);
    let ann = sign_up(&app, EMAIL).await;

    let nobody = json!({ "email": "bob@example.com" });
    app.post("/auth/password/forgot", nobody)
        .await
        .assert_status(202);
    assert!(app.mails().await.is_empty());

    let body = json!({ "email": EMAIL });
    app.post("/auth/password/forgot", body)
        .await
        .assert_status(202);
    let mails = app.mails().await;
    assert_eq!((mails.len(), mails[0].to.as_str()), (1, EMAIL));
    let (_, token) = mails[0].text.split_once("token=").unwrap();
    let token = token.split_whitespace().next().unwrap();

    let body = json!({ "token": token, "password": "battery staple" });
    app.post("/auth/password/reset", &body)
        .await
        .assert_status(204);
    app.post("/auth/password/reset", &body)
        .await
        .assert_status(422);

    ann.get("/auth/me").await.assert_status(401);
    let old = json!({ "email": EMAIL, "password": PASSWORD });
    app.post("/auth/login", old).await.assert_status(401);
    let new = json!({ "email": EMAIL, "password": "battery staple" });
    app.post("/auth/login", new).await.assert_status(200);
}

#[sqlx::test]
async fn nobody_can_try_many_passwords(db: Db) {
    let app = TestApp::with::<Api>(db, |_| {});
    let wrong = json!({ "email": EMAIL, "password": "wrong horse" });
    for _ in 0..21 {
        if app.post("/auth/login", &wrong).await.status == 429 {
            return;
        }
    }
    panic!("there is no limit");
}
