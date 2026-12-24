use everyrust_api::{auth::hash_password, prelude::*};
use sqlx::migrate::Migrator;

use crate::{models::User, routes::routes};

static MIGRATOR: Migrator = sqlx::migrate!();

pub struct Api;

impl App for Api {
    const NAME: &'static str = "{{ name }}";

    fn routes() -> OpenApiRouter<Ctx> {
        routes()
    }

    fn migrator() -> &'static Migrator {
        &MIGRATOR
    }

    /// Data to start with. `everyrust-api db seed` runs this, and it can run again.
    async fn seed(ctx: &Ctx) -> Result<()> {
        let email = "ann@example.com";
        let is_new = !User::query()
            .filter(User::EMAIL.eq(email))
            .exists(&ctx.db)
            .await?;
        if is_new && !ctx.config.environment.is_production() {
            let password_hash = hash_password("correct horse".to_owned()).await?;
            User::register(&ctx.db, email, password_hash).await?;
        }
        Ok(())
    }
}
