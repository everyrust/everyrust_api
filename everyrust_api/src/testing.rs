//! Tests an app without a server.
//!
//! `#[sqlx::test]` gives each test its own empty database, so tests can run at the same time:
//!
//! ```ignore
//! #[sqlx::test]
//! async fn says_who_i_am(db: Db) {
//!     let app = TestApp::new::<MyApi>(db);
//!     app.get("/auth/me").await.assert_status(401);
//! }
//! ```

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use tower::ServiceExt;

use crate::{App, Cache, Config, Ctx, Environment, Mail, once, orm::Db, server::router};

/// An app that a test can send requests to.
#[derive(Debug, Clone)]
pub struct TestApp {
    router: Router,
    pub ctx: Ctx,
    token: Option<String>,
    key: Option<String>,
}

/// What the app answered.
#[derive(Debug)]
pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl TestApp {
    /// Without a rate limit. Mails are kept, see [`mails`](Self::mails).
    pub fn new<A: App>(db: Db) -> Self {
        Self::with::<A>(db, |config| config.rate_limit.enabled = false)
    }

    /// With other settings.
    pub fn with<A: App>(db: Db, change: impl FnOnce(&mut Config)) -> Self {
        let mut config = Config {
            environment: Environment::Test,
            ..Config::default()
        };
        change(&mut config);
        let ctx = Ctx::new(db, Cache::memory(), config).expect("the settings are valid");
        Self {
            router: router::<A>(ctx.clone()).expect("the settings are valid"),
            ctx,
            token: None,
            key: None,
        }
    }

    /// The same app, for a client that sends this token.
    #[must_use]
    pub fn token(&self, token: impl Into<String>) -> Self {
        Self {
            token: Some(token.into()),
            ..self.clone()
        }
    }

    /// The same app, for a client that sends this `Idempotency-Key` with each request.
    #[must_use]
    pub fn key(&self, key: impl Into<String>) -> Self {
        Self {
            key: Some(key.into()),
            ..self.clone()
        }
    }

    pub async fn get(&self, path: &str) -> TestResponse {
        self.send(Method::GET, path, None).await
    }

    pub async fn post(&self, path: &str, body: impl Serialize) -> TestResponse {
        self.send(Method::POST, path, Some(json(body))).await
    }

    pub async fn put(&self, path: &str, body: impl Serialize) -> TestResponse {
        self.send(Method::PUT, path, Some(json(body))).await
    }

    pub async fn patch(&self, path: &str, body: impl Serialize) -> TestResponse {
        self.send(Method::PATCH, path, Some(json(body))).await
    }

    pub async fn delete(&self, path: &str) -> TestResponse {
        self.send(Method::DELETE, path, None).await
    }

    async fn send(&self, method: Method, path: &str, body: Option<Vec<u8>>) -> TestResponse {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = &self.token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(key) = &self.key {
            request = request.header(once::HEADER, key);
        }
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let request = request
            .body(body.map_or_else(Body::empty, Body::from))
            .expect("the path is valid");
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("the app always answers");
        let (parts, body) = response.into_parts();
        let body = body.collect().await.expect("the body can be read");
        TestResponse {
            status: parts.status,
            headers: parts.headers,
            body: body.to_bytes().to_vec(),
        }
    }

    /// The mails until now, after waiting for those that are still on their way.
    pub async fn mails(&self) -> Vec<Mail> {
        self.ctx.tasks.finish().await;
        self.ctx.mailer.kept()
    }
}

fn json(body: impl Serialize) -> Vec<u8> {
    serde_json::to_vec(&body).expect("the body can be JSON")
}

impl TestResponse {
    /// Panics with the answer if the status is another one.
    #[track_caller]
    #[allow(clippy::must_use_candidate, clippy::return_self_not_must_use)]
    pub fn assert_status(self, status: u16) -> Self {
        assert_eq!(
            self.status.as_u16(),
            status,
            "{}",
            String::from_utf8_lossy(&self.body)
        );
        self
    }

    #[track_caller]
    pub fn json<T: DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|error| panic!("{error} in {:?}", String::from_utf8_lossy(&self.body)))
    }

    /// The JSON as it is, to look at some fields.
    #[track_caller]
    pub fn value(&self) -> Value {
        self.json()
    }
}
