//! A framework for APIs in Rust, with conventions instead of configuration.
//!
//! Start with the command `everyrust-api new my-api`. It makes an app with login, a
//! database, tests and a Dockerfile, and `everyrust-api generate scaffold` adds to it.
//!
//! - [`orm`]: models, queries and relations
//! - [`Cache`], [`RateLimit`], [`Mailer`]: ready to use from [`Ctx`]
//! - [`Input`], [`Page`], [`Error`]: what comes in, and what goes out if it is wrong
//! - [`once!`]: work that is done once, also if a client sends it again
//! - [`changes`]: rows that devices change without a connection, and get from the others
//! - [`auth`]: passwords and tokens
//! - [`testing`]: requests to the app in tests, without a server

// The derive macros write `::everyrust_api`, also in this crate.
extern crate self as everyrust_api;

pub mod auth;
mod cache;
pub mod changes;
mod cli;
mod config;
mod console;
mod ctx;
mod error;
mod input;
mod mail;
mod once;
pub mod orm;
mod page;
mod rate_limit;
mod server;
pub mod testing;

pub use axum;
pub use chrono;
pub use everyrust_api_macros::{Changes, Model};
pub use serde_json;
pub use sqlx;
pub use utoipa;
pub use utoipa_axum;
pub use uuid;
pub use validator;

pub use cache::Cache;
pub use cli::run;
pub use config::{
    Auth, CacheConfig, Config, Database, Environment, MailConfig, RateLimitConfig, Server,
};
pub use console::Console;
pub use ctx::{App, Ctx, Tasks};
pub use error::{Error, FieldError, Problem, Result};
pub use input::{Id, Input};
pub use mail::{Mail, Mailer};
#[doc(hidden)]
pub use once::Claim;
pub use once::{Answer, IdempotencyKey, Once};
pub use page::{Page, Paged};
pub use rate_limit::RateLimit;
pub use server::router;

/// What most files of an app need.
pub mod prelude {
    /// `routes!` looks for this name.
    pub use axum;

    pub use axum::{Json, extract::State, http::StatusCode};
    pub use chrono::{DateTime, NaiveDate, Utc};
    pub use utoipa_axum::{router::OpenApiRouter, routes};
    pub use uuid::Uuid;

    pub use crate::{
        App, Cache, Changes, Ctx, Error, Id, IdempotencyKey, Input, Mail, Mailer, Model, Page,
        Paged, Problem, RateLimit, Result, once,
        orm::{Changes, Db, Model, Query, Tx},
        transaction,
    };
}
