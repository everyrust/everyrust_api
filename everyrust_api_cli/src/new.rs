use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};
use chrono::{TimeDelta, Utc};
use everyrust_api_names as names;
use serde::Serialize;

use crate::{
    field::is_name,
    project::{fill, format, write},
};

#[derive(Serialize)]
struct Values {
    /// Such as `my_api`.
    name: String,
    /// Such as `my-api`.
    title: String,
    dependency: String,
}

macro_rules! files {
    ($($path:literal = $template:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../templates/app/", $template)))),*]
    };
}

const FILES: &[(&str, &str)] = files![
    ".dockerignore" = "dockerignore",
    ".env" = "env",
    ".env.example" = "env",
    ".github/workflows/ci.yaml" = "github/ci.yaml",
    ".gitignore" = "gitignore",
    "Cargo.toml" = "Cargo.toml",
    "Dockerfile" = "Dockerfile",
    "README.md" = "README.md",
    "build.rs" = "build.rs",
    "compose.yaml" = "compose.yaml",
    "config.toml" = "config.toml",
    "src/app.rs" = "src/app.rs",
    "src/auth.rs" = "src/auth.rs",
    "src/controllers/auth.rs" = "src/controllers/auth.rs",
    "src/controllers/mod.rs" = "src/controllers/mod.rs",
    "src/lib.rs" = "src/lib.rs",
    "src/mails/mod.rs" = "src/mails/mod.rs",
    "src/mails/password_reset.html" = "src/mails/password_reset.html",
    "src/mails/password_reset.rs" = "src/mails/password_reset.rs",
    "src/mails/password_reset.txt" = "src/mails/password_reset.txt",
    "src/main.rs" = "src/main.rs",
    "src/models/mod.rs" = "src/models/mod.rs",
    "src/models/password_reset.rs" = "src/models/password_reset.rs",
    "src/models/session.rs" = "src/models/session.rs",
    "src/models/user.rs" = "src/models/user.rs",
    "src/routes.rs" = "src/routes.rs",
    "tests/auth.rs" = "tests/auth.rs",
    "tests/common/mod.rs" = "tests/common/mod.rs",
];

/// The name of each migration, how to do it, and how to undo it.
const MIGRATIONS: &[(&str, &str, &str)] = &[
    (
        "create_users",
        include_str!("../templates/app/migrations/create_users.up.sql"),
        include_str!("../templates/app/migrations/create_users.down.sql"),
    ),
    (
        "create_idempotency_keys",
        include_str!("../templates/app/migrations/create_idempotency_keys.up.sql"),
        include_str!("../templates/app/migrations/create_idempotency_keys.down.sql"),
    ),
    (
        "create_synced_rows",
        include_str!("../templates/app/migrations/create_synced_rows.up.sql"),
        include_str!("../templates/app/migrations/create_synced_rows.down.sql"),
    ),
];

/// Names that an app can't have, because it uses these crates.
const CRATES: &[&str] = &[
    "everyrust_api",
    "serde",
    "serde_json",
    "sqlx",
    "tokio",
    "tracing",
    "utoipa",
    "validator",
    "std",
    "core",
    "alloc",
    "test",
];

pub fn create(folder: &Path, framework: Option<&Path>) -> Result<()> {
    let title = folder
        .file_name()
        .and_then(|name| name.to_str())
        .context("the folder needs a name")?
        .to_owned();
    let name = names::snake(&title);
    if !is_name(&name) || CRATES.contains(&name.as_str()) {
        bail!("{title} can't be the name of an app. Use something like my-api");
    }
    if folder.exists() && fs::read_dir(folder)?.next().is_some() {
        bail!("{} exists already, and is not empty", folder.display());
    }
    let dependency = match framework {
        Some(path) => {
            let path = path
                .join("everyrust_api")
                .canonicalize()
                .with_context(|| format!("there is no everyrust_api in {}", path.display()))?;
            format!("path = {:?}", path.display().to_string())
        }
        None => "git = \"https://github.com/everyrust/everyrust_api\"".to_owned(),
    };
    let values = Values {
        name,
        title,
        dependency,
    };
    for (path, template) in FILES {
        write(&folder.join(path), &fill(template, &values)?)?;
    }
    // Each has a second of its own, and the last one is now.
    let now = Utc::now();
    for (age, (name, up, down)) in (0..).zip(MIGRATIONS.iter().rev()) {
        let version = (now - TimeDelta::seconds(age)).format("%Y%m%d%H%M%S");
        for (kind, text) in [("up", up), ("down", down)] {
            let path = format!("migrations/{version}_{name}.{kind}.sql");
            write(&folder.join(path), text)?;
        }
    }
    format(FILES.iter().map(|(path, _)| folder.join(path)));
    start_git(folder);

    println!("Created {} in {}", values.title, folder.display());
    println!();
    println!("  cd {}", folder.display());
    println!("  everyrust-api db setup     # needs Postgres. .env says where it is");
    println!("  everyrust-api server");
    println!();
    println!("Then add something:");
    println!("  everyrust-api generate scaffold Post title:string body:text user:references");
    Ok(())
}

/// Like `cargo new`, but not inside of another repository.
fn start_git(folder: &Path) {
    let git = |arguments: &[&str]| {
        Command::new("git")
            .args(arguments)
            .current_dir(folder)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    if !git(&["rev-parse", "--git-dir"]) {
        git(&["init", "--initial-branch", "main"]);
    }
}
