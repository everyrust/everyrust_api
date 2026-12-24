#![allow(dead_code)]

use everyrust_api::{orm::Db, testing::TestApp};
use {{ name }}::Api;
use serde_json::json;

pub const PASSWORD: &str = "correct horse";

pub fn app(db: Db) -> TestApp {
    TestApp::new::<Api>(db)
}

/// The app for someone who has an account and is signed in.
pub async fn sign_up(app: &TestApp, email: &str) -> TestApp {
    let body = json!({ "email": email, "password": PASSWORD });
    let answer = app.post("/auth/register", body).await.assert_status(201);
    app.token(answer.value()["token"].as_str().unwrap())
}
