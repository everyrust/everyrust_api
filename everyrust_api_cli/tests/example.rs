//! `examples/blog` is exactly what the commands below make. After a change of the templates,
//! `UPDATE_EXAMPLE=1 cargo test -p everyrust_api_cli --test example` makes it again.

use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const COMMANDS: &[&str] = &[
    "generate scaffold Post title:string body:text published:bool user:references",
    "generate scaffold Comment body:text post:references user:references",
    "generate mailer Welcome",
];

/// Files that only one computer has, or that cargo makes.
const SKIP: &[&str] = &[".env", ".git", "target", "Cargo.lock"];

fn read(root: &Path, folder: &Path, files: &mut BTreeMap<PathBuf, String>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if SKIP.iter().any(|name| path.ends_with(name)) {
        } else if path.is_dir() {
            read(root, &path, files);
        } else {
            let text = fs::read_to_string(&path).unwrap();
            files.insert(path.strip_prefix(root).unwrap().to_owned(), text);
        }
    }
}

/// Migrations have the time in their names. Here they are only numbered.
fn number_migrations(files: BTreeMap<PathBuf, String>) -> BTreeMap<PathBuf, String> {
    let mut versions = Vec::new();
    files
        .into_iter()
        .map(|(path, text)| {
            let Ok(name) = path.strip_prefix("migrations") else {
                return (path, text);
            };
            let (version, rest) = name.to_str().unwrap().split_once('_').unwrap();
            if versions.last().is_none_or(|last| last != version) {
                versions.push(version.to_owned());
            }
            let version = 20_260_101_000_000 + versions.len();
            (format!("migrations/{version}_{rest}").into(), text)
        })
        .collect()
}

#[test]
fn the_example_is_what_the_commands_make() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let run = |folder: &Path, arguments: &str| {
        let status = Command::new(env!("CARGO_BIN_EXE_everyrust-api"))
            .args(arguments.split_whitespace())
            .current_dir(folder)
            .status()
            .unwrap();
        assert!(status.success(), "{arguments}");
    };
    run(folder.path(), "new blog");
    let app = folder.path().join("blog");
    for command in COMMANDS {
        run(&app, command);
    }

    let mut new = BTreeMap::new();
    read(&app, &app, &mut new);
    let mut new = number_migrations(new);
    // The example uses the framework next to it.
    let manifest = new.get_mut(Path::new("Cargo.toml")).unwrap();
    *manifest = manifest.replace(
        "git = \"https://github.com/everyrust/everyrust_api\"",
        "path = \"../../everyrust_api\"",
    );

    let example = repository.join("examples/blog");
    let mut old = BTreeMap::new();
    if example.exists() {
        read(&example, &example, &mut old);
    }
    if env::var_os("UPDATE_EXAMPLE").is_some() {
        for path in old.keys().filter(|path| !new.contains_key(*path)) {
            fs::remove_file(example.join(path)).unwrap();
        }
        for (path, text) in &new {
            let path = example.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        return;
    }
    let all: Vec<_> = new.keys().chain(old.keys()).collect();
    for path in all {
        assert!(
            new.get(path) == old.get(path),
            "examples/blog/{} is old. Run UPDATE_EXAMPLE=1 cargo test -p everyrust_api_cli --test example",
            path.display()
        );
    }
}
