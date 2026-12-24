use std::{collections::HashSet, process::ExitCode};

use anyhow::Context;
use clap::{Parser, Subcommand};
use sqlx::{Connection, PgConnection, Postgres, migrate::MigrateDatabase};
use tracing_subscriber::EnvFilter;

use crate::{App, Config, Console, Ctx, Environment, Result, ctx::database_url, server};

#[derive(Parser)]
#[command(about = "Runs the app", version)]
struct Arguments {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start the server. This is also what happens without a command
    #[command(alias = "s")]
    Server,
    /// Create, change and fill the database
    #[command(subcommand)]
    Db(Database),
    /// List the paths
    Routes,
    /// Print the description of the API as JSON, for other tools
    Openapi {
        /// Print YAML
        #[arg(long)]
        yaml: bool,
    },
    /// Look at the data, and change it
    #[command(alias = "c")]
    Console {
        /// Allow changes in production
        #[arg(long)]
        write: bool,
    },
}

#[derive(Subcommand)]
enum Database {
    /// Create the database
    Create,
    /// Remove the database and everything in it
    Drop,
    /// Run the migrations that are new
    Migrate,
    /// Undo the last migration
    Rollback {
        /// How many to undo
        #[arg(long, default_value_t = 1)]
        steps: usize,
    },
    /// List the migrations
    Status,
    /// Fill the database with data to start with
    Seed,
    /// Create, migrate and seed
    Setup,
    /// Drop, and then setup
    Reset,
}

/// Runs the command that is in the arguments of the program. Call it in `main`.
pub async fn run<A: App>() -> ExitCode {
    let arguments = Arguments::parse();
    match execute::<A>(arguments.command.unwrap_or(Command::Server)).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(crate::Error::Internal(error)) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn execute<A: App>(command: Command) -> Result<()> {
    match command {
        Command::Routes => {
            routes::<A>();
            Ok(())
        }
        Command::Openapi { yaml } => {
            let api = server::openapi::<A>();
            if yaml {
                let yaml = api.to_yaml().context("the description can't be YAML")?;
                print!("{yaml}");
            } else {
                let json = api
                    .to_pretty_json()
                    .context("the description can't be JSON")?;
                println!("{json}");
            }
            Ok(())
        }
        Command::Server => {
            let config = Config::load()?;
            log(config.environment);
            let ctx = Ctx::connect(A::NAME, config).await?;
            let waiting = waiting::<A>(&ctx).await?;
            if waiting > 0 {
                tracing::warn!("{waiting} migrations are new. `db migrate` runs them");
            }
            server::serve::<A>(ctx).await
        }
        Command::Db(command) => {
            let config = Config::load()?;
            log(config.environment);
            database::<A>(command, config).await
        }
        Command::Console { write } => {
            let config = Config::load()?;
            let write = write || !config.environment.is_production();
            let name = config.environment.name();
            let ctx = Ctx::connect(A::NAME, config).await?;
            Console::new(ctx.db, write).run(A::NAME, name).await
        }
    }
}

fn log(environment: Environment) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn"));
    let log = tracing_subscriber::fmt().with_env_filter(filter);
    // Only if nobody else has set up a log.
    if environment.is_production() {
        log.json().flatten_event(true).try_init().ok();
    } else {
        log.with_target(false).try_init().ok();
    }
}

fn routes<A: App>() {
    let api = server::openapi::<A>();
    let mut rows = Vec::new();
    for (path, item) in &api.paths.paths {
        for (method, operation) in [
            ("GET", &item.get),
            ("POST", &item.post),
            ("PUT", &item.put),
            ("PATCH", &item.patch),
            ("DELETE", &item.delete),
        ] {
            if let Some(operation) = operation {
                let lock = if operation.security.is_some() {
                    "token"
                } else {
                    ""
                };
                let about = operation.summary.clone().unwrap_or_default();
                rows.push((method, path, lock, about));
            }
        }
    }
    let width = rows.iter().map(|row| row.1.len()).max().unwrap_or(0);
    for (method, path, lock, about) in rows {
        println!("{method:<7} {path:<width$}  {lock:<5}  {about}");
    }
}

async fn database<A: App>(command: Database, config: Config) -> Result<()> {
    let url = database_url(&config)?.to_owned();
    if config.environment.is_production() && matches!(command, Database::Drop | Database::Reset) {
        return Err(anyhow::anyhow!("this would remove the data in production").into());
    }
    match command {
        Database::Create => create(&url).await,
        Database::Drop => drop_database(&url).await,
        Database::Migrate => migrate::<A>(&url).await,
        Database::Rollback { steps } => rollback::<A>(&url, steps).await,
        Database::Status => status::<A>(&url).await,
        Database::Seed => seed::<A>(config).await,
        Database::Setup => {
            create(&url).await?;
            migrate::<A>(&url).await?;
            seed::<A>(config).await
        }
        Database::Reset => {
            drop_database(&url).await?;
            create(&url).await?;
            migrate::<A>(&url).await?;
            seed::<A>(config).await
        }
    }
}

async fn create(url: &str) -> Result<()> {
    if Postgres::database_exists(url)
        .await
        .context("could not reach Postgres. Is it running, and is DATABASE_URL right?")?
    {
        println!("The database exists already");
    } else {
        Postgres::create_database(url).await?;
        println!("Created the database");
    }
    Ok(())
}

async fn drop_database(url: &str) -> Result<()> {
    Postgres::drop_database(url)
        .await
        .context("could not remove the database. Is something still connected to it?")?;
    println!("Removed the database");
    Ok(())
}

async fn seed<A: App>(config: Config) -> Result<()> {
    let ctx = Ctx::connect(A::NAME, config).await?;
    A::seed(&ctx).await?;
    ctx.tasks.finish().await;
    println!("Seeded");
    Ok(())
}

async fn connect(url: &str) -> Result<PgConnection> {
    Ok(PgConnection::connect(url)
        .await
        .context("could not connect to the database. `db create` makes it")?)
}

/// The versions that ran, oldest first.
async fn applied(connection: &mut PgConnection) -> Result<Vec<i64>> {
    let exists: bool = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
        .fetch_one(&mut *connection)
        .await?;
    if !exists {
        return Ok(Vec::new());
    }
    Ok(
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success ORDER BY version")
            .fetch_all(connection)
            .await?,
    )
}

fn all<A: App>() -> impl Iterator<Item = (i64, String)> {
    A::migrator()
        .iter()
        .filter(|m| !m.migration_type.is_down_migration())
        .map(|m| (m.version, m.description.to_string()))
}

async fn waiting<A: App>(ctx: &Ctx) -> Result<usize> {
    let mut connection = ctx.db.acquire().await?;
    let done: HashSet<i64> = applied(&mut connection).await?.into_iter().collect();
    Ok(all::<A>().filter(|(v, _)| !done.contains(v)).count())
}

async fn migrate<A: App>(url: &str) -> Result<()> {
    let mut connection = connect(url).await?;
    let before: HashSet<i64> = applied(&mut connection).await?.into_iter().collect();
    A::migrator()
        .run(&mut connection)
        .await
        .context("a migration failed")?;
    let mut ran = 0;
    for (version, name) in all::<A>().filter(|(v, _)| !before.contains(v)) {
        println!("Ran {version} {name}");
        ran += 1;
    }
    if ran == 0 {
        println!("The database is up to date");
    }
    Ok(())
}

async fn rollback<A: App>(url: &str, steps: usize) -> Result<()> {
    let mut connection = connect(url).await?;
    let done = applied(&mut connection).await?;
    if done.is_empty() || steps == 0 {
        println!("There is nothing to undo");
        return Ok(());
    }
    let keep = done.len().saturating_sub(steps);
    let target = keep.checked_sub(1).map_or(0, |i| done[i]);
    A::migrator()
        .undo(&mut connection, target)
        .await
        .context("could not undo a migration")?;
    for version in done[keep..].iter().rev() {
        println!("Undid {version}");
    }
    Ok(())
}

async fn status<A: App>(url: &str) -> Result<()> {
    let mut connection = connect(url).await?;
    let done: HashSet<i64> = applied(&mut connection).await?.into_iter().collect();
    for (version, name) in all::<A>() {
        let state = if done.contains(&version) {
            "done"
        } else {
            "new"
        };
        println!("{state:<4}  {version}  {name}");
    }
    let known: HashSet<i64> = all::<A>().map(|(v, _)| v).collect();
    if let Some(version) = done.difference(&known).next() {
        return Err(anyhow::anyhow!("{version} ran, but its file is missing").into());
    }
    Ok(())
}
