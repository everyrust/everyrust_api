use std::{sync::Arc, time::Duration};

use anyhow::Context;
use axum::extract::FromRef;
use sqlx::{migrate::Migrator, postgres::PgPoolOptions};
use tokio_util::task::TaskTracker;
use utoipa_axum::router::OpenApiRouter;

use crate::{Cache, Config, Mailer, Result, orm::Db};

/// An app: its name, its paths and its database.
#[allow(async_fn_in_trait)]
pub trait App {
    /// Such as `my_api`.
    const NAME: &'static str;

    fn routes() -> OpenApiRouter<Ctx>;

    /// `static MIGRATOR: Migrator = sqlx::migrate!();`
    fn migrator() -> &'static Migrator;

    /// Fills the database with data to start with. It can run more than once.
    async fn seed(_ctx: &Ctx) -> Result<()> {
        Ok(())
    }
}

/// What a request can use. Handlers get it with `State(ctx): State<Ctx>`.
#[derive(Debug, Clone)]
pub struct Ctx {
    pub db: Db,
    pub config: Arc<Config>,
    pub cache: Cache,
    pub mailer: Mailer,
    pub tasks: Tasks,
}

impl Ctx {
    pub(crate) async fn connect(name: &str, config: Config) -> Result<Self> {
        let db = PgPoolOptions::new()
            .max_connections(config.database.max_connections)
            .acquire_timeout(Duration::from_secs(config.database.acquire_timeout))
            .connect(database_url(&config)?)
            .await
            .context("could not connect to the database. `db create` makes it")?;
        let cache = match &config.cache.redis_url {
            Some(url) => Cache::redis(url, name).await?,
            None => Cache::memory(),
        };
        Self::new(db, cache, config)
    }

    pub(crate) fn new(db: Db, cache: Cache, config: Config) -> Result<Self> {
        let tasks = Tasks::default();
        Ok(Self {
            db,
            cache,
            mailer: Mailer::new(&config, tasks.clone())?,
            config: Arc::new(config),
            tasks,
        })
    }
}

pub(crate) fn database_url(config: &Config) -> Result<&str> {
    if config.database.url.is_empty() {
        return Err(anyhow::anyhow!("set DATABASE_URL, for example in the file .env").into());
    }
    Ok(&config.database.url)
}

impl FromRef<Ctx> for Db {
    fn from_ref(ctx: &Ctx) -> Self {
        ctx.db.clone()
    }
}

impl FromRef<Ctx> for Cache {
    fn from_ref(ctx: &Ctx) -> Self {
        ctx.cache.clone()
    }
}

impl FromRef<Ctx> for Mailer {
    fn from_ref(ctx: &Ctx) -> Self {
        ctx.mailer.clone()
    }
}

/// Work that goes on after the response. The app waits for it before it stops, but a crash
/// loses it.
#[derive(Debug, Clone, Default)]
pub struct Tasks(TaskTracker);

impl Tasks {
    pub fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        self.0.spawn(task);
    }

    /// Waits until everything is done.
    pub async fn finish(&self) {
        self.0.close();
        self.0.wait().await;
        self.0.reopen();
    }
}
