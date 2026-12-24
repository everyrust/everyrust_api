//! Makes an app with every kind of generator, and checks that it works.
//!
//! This compiles a whole app, so it only runs with `cargo test -- --ignored`. It needs
//! Postgres at `DATABASE_URL`.

use std::{env, path::Path, process::Command};

fn run(folder: &Path, database: &str, program: &str, arguments: &str) -> String {
    let output = Command::new(program)
        .args(arguments.split_whitespace())
        .current_dir(folder)
        .env("DATABASE_URL", database)
        .env(
            "CARGO_TARGET_DIR",
            Path::new(env!("CARGO_TARGET_TMPDIR")).join("app"),
        )
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{program} {arguments}\n{text}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    text
}

#[test]
#[ignore = "compiles a whole app"]
fn a_new_app_works() {
    let database = env::var("DATABASE_URL").expect("DATABASE_URL says where Postgres is");
    let everyrust = env!("CARGO_BIN_EXE_everyrust-api");
    let framework = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let new = format!("new my-api --path {}", framework.display());
    run(folder.path(), &database, everyrust, &new);

    let app = folder.path().join("my-api");
    for arguments in [
        "scaffold BlogPost title:string body:text? order:int published:bool slug:string:unique user:references",
        "scaffold Comment body:text blog_post:references",
        "scaffold Tea name price:float big:bigint link:url? brewed:date tags:json at:datetime contact:email code:uuid --public",
        "scaffold Note text:text",
        "scaffold Label name:string note:references --public",
        "model Category name:string category:references?",
        "mailer Welcome",
        "controller Reports",
        "migration add_nickname_to_users nickname:string?",
        "migration tidy_up",
    ] {
        run(&app, &database, everyrust, &format!("generate {arguments}"));
    }
    run(&app, &database, "cargo", "fmt --check");
    run(
        &app,
        &database,
        "cargo",
        "clippy --all-targets -- -D warnings",
    );
    run(&app, &database, "cargo", "test");

    // A database of its own, next to the one of the tests.
    let own = format!("{database}_new_app");
    let api = |arguments: &str| run(&app, &own, everyrust, arguments);
    api("db setup");
    api("db rollback --steps 3");
    assert!(api("db status").contains("create users"));
    api("db migrate");
    assert!(api("routes").contains("/blog-posts/{id}"));
    assert!(api("openapi").contains("\"/teas\""));
    assert!(api("openapi --yaml").contains("\n  /teas:\n"));
    api("db reset");
    api("db drop");
}
