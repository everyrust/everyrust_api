use anyhow::{Context, Result, bail};
use chrono::Utc;
use everyrust_api_names as names;
use serde::Serialize;

use crate::{
    field::{Field, is_name, quote},
    project::{Changes, Project, fill},
};

/// Everything that the templates need to know about a model.
#[derive(Serialize)]
#[allow(clippy::struct_field_names)]
struct Model {
    /// `BlogPost`
    model: String,
    /// `blog_post`
    name: String,
    /// `blog_posts`
    table: String,
    /// `blog-posts`
    path: String,
    /// `blog post`
    words: String,
    words_plural: String,
    fields: Vec<Field>,
    /// The fields that a client sends.
    inputs: Vec<Field>,
    /// Belongs to the user who is signed in.
    owned: bool,
    public: bool,
    /// A test can make one without making something else first.
    full: bool,
}

/// Names that the code of an app uses for something else.
const TAKEN: &[&str] = &[
    "Answer",
    "App",
    "Box",
    "Cache",
    "Changes",
    "Credentials",
    "Ctx",
    "CurrentUser",
    "Db",
    "Err",
    "Error",
    "Id",
    "IdempotencyKey",
    "Input",
    "Json",
    "Mail",
    "Mailer",
    "Model",
    "None",
    "Ok",
    "Option",
    "Page",
    "Paged",
    "Problem",
    "Query",
    "RateLimit",
    "Result",
    "Self",
    "Some",
    "State",
    "StatusCode",
    "String",
    "Uuid",
    "Vec",
];

impl Model {
    fn new(name: &str, fields: &[String], public: bool) -> Result<Self> {
        let model = names::model(name);
        let name = names::snake(&model);
        if !is_name(&name) {
            bail!("{model:?} can't be the name of a model. Use something like Post");
        }
        if TAKEN.contains(&model.as_str()) {
            bail!(
                "{model} is a name of Everyrust API or Rust. Use another one, such as Web{model}"
            );
        }
        let fields = Field::parse_all(fields)?;
        let owned = !public
            && fields
                .iter()
                .any(|f| f.references.as_deref() == Some("User") && !f.optional);
        let inputs: Vec<Field> = fields
            .iter()
            .filter(|f| !(owned && f.column == "user_id"))
            .cloned()
            .collect();
        if inputs.is_empty() {
            bail!("{model} needs a field that people can fill, such as title:string");
        }
        let table = names::table(&model);
        Ok(Self {
            path: table.replace('_', "-"),
            words: name.replace('_', " "),
            words_plural: table.replace('_', " "),
            full: inputs.iter().all(|f| f.references.is_none() || f.optional),
            model,
            name,
            table,
            fields,
            inputs,
            owned,
            public,
        })
    }
}

pub fn scaffold(project: &Project, name: &str, fields: &[String], public: bool) -> Result<()> {
    let model = Model::new(name, fields, public)?;
    let mut changes = Changes::default();
    add_model(project, &model, &mut changes)?;
    add_controller(
        project,
        &model.table,
        fill(include_str!("../templates/generate/controller.rs"), &model)?,
        &mut changes,
    )?;
    changes.create(
        format!("tests/{}.rs", model.table),
        fill(include_str!("../templates/generate/test.rs"), &model)?,
    );
    project.write(&changes)?;
    println!("\n`everyrust-api db migrate` creates the table, and `cargo test` tests the paths.");
    if model.public {
        println!(
            "Everyone can read and change /{} without a token.",
            model.path
        );
    } else if !model.owned {
        println!(
            "Everyone with an account can read and change every {}. With user:references, only \
             the owner can.",
            model.words
        );
    }
    Ok(())
}

pub fn model(project: &Project, name: &str, fields: &[String]) -> Result<()> {
    let model = Model::new(name, fields, false)?;
    let mut changes = Changes::default();
    add_model(project, &model, &mut changes)?;
    project.write(&changes)?;
    println!("\n`everyrust-api db migrate` creates the table.");
    Ok(())
}

fn add_model(project: &Project, model: &Model, changes: &mut Changes) -> Result<()> {
    let table = quote(&model.table);
    let up = fill(include_str!("../templates/generate/table.up.sql"), model)?.replacen(
        &format!("TABLE {} (", model.table),
        &format!("TABLE {table} ("),
        1,
    );
    add_migration(
        project,
        &format!("create_{}", model.table),
        up,
        format!("DROP TABLE {table};\n"),
        changes,
    )?;
    changes.create(
        format!("src/models/{}.rs", model.name),
        fill(include_str!("../templates/generate/model.rs"), model)?,
    );
    let path = "src/models/mod.rs";
    let lines = [
        format!("mod {};", model.name),
        format!("pub use {}::{{{}, {1}Input}};", model.name, model.model),
    ];
    changes.change(path, add_module(&project.read(path)?, &lines));

    // `post.comments()` on the other side.
    for field in &model.fields {
        let Some(parent) = &field.references else {
            continue;
        };
        if *parent == model.model {
            continue;
        }
        let path = format!("src/models/{}.rs", names::snake(parent));
        if !project.exists(&path) {
            bail!("there is no model {parent}. Generate it first");
        }
        let text = project.read(&path)?;
        let start = format!("pub struct {parent} {{");
        if !text.contains(&start) {
            bail!("could not find `{start}` in {path}");
        }
        let relation = format!("#[has_many({}: super::{})]\n", model.table, model.model);
        changes.change(
            path,
            text.replacen(&start, &format!("{relation}{start}"), 1),
        );
    }
    Ok(())
}

pub fn controller(project: &Project, name: &str) -> Result<()> {
    #[derive(Serialize)]
    struct Values {
        path: String,
    }

    let name = names::snake(name);
    if !is_name(&name) {
        bail!("{name:?} can't be the name of a controller. Use something like reports");
    }
    let path = name.replace('_', "-");
    let text = fill(
        include_str!("../templates/generate/empty_controller.rs"),
        Values { path },
    )?;
    let mut changes = Changes::default();
    add_controller(project, &name, text, &mut changes)?;
    project.write(&changes)
}

fn add_controller(
    project: &Project,
    name: &str,
    text: String,
    changes: &mut Changes,
) -> Result<()> {
    changes.create(format!("src/controllers/{name}.rs"), text);
    let path = "src/controllers/mod.rs";
    let modules = add_module(&project.read(path)?, &[format!("pub mod {name};")]);
    changes.change(path, modules);

    let path = "src/routes.rs";
    let routes = project.read(path)?;
    let marker = "// everyrust-api adds controllers above this line.";
    let (before, after) = routes
        .split_once(marker)
        .with_context(|| format!("{path} needs the line `{marker}` after the last controller"))?;
    let before = before.trim_end();
    changes.change(
        path,
        format!("{before}\n.merge(controllers::{name}::routes())\n    {marker}{after}"),
    );
    Ok(())
}

/// Adds `mod` lines after the others, and the same for `pub use`.
fn add_module(text: &str, new: &[String]) -> String {
    let mut lines: Vec<String> = text.lines().map(ToOwned::to_owned).collect();
    for line in new {
        let word = line.split(' ').take(2).collect::<Vec<_>>();
        let start = if word[0] == "mod" {
            "mod "
        } else {
            &word.join(" ")
        };
        let place = lines
            .iter()
            .rposition(|l| l.starts_with(start))
            .map_or(lines.len(), |i| {
                // A `pub use` can have more than one line.
                (i..lines.len())
                    .find(|i| lines[*i].ends_with(';'))
                    .map_or(lines.len(), |i| i + 1)
            });
        lines.insert(place, line.clone());
    }
    lines.join("\n") + "\n"
}

pub fn mailer(project: &Project, name: &str) -> Result<()> {
    #[derive(Serialize)]
    struct Values {
        name: String,
        title: String,
    }

    let name = names::snake(name);
    if !is_name(&name) {
        bail!("{name:?} can't be the name of a mail. Use something like welcome");
    }
    let words = name.replace('_', " ");
    let title = words[..1].to_uppercase() + &words[1..];
    let values = Values { name, title };
    let name = &values.name;
    let mut changes = Changes::default();
    changes.create(
        format!("src/mails/{name}.rs"),
        fill(include_str!("../templates/generate/mail.rs"), &values)?,
    );
    changes.create(
        format!("src/mails/{name}.txt"),
        "Hello {{ email }}\n".to_owned(),
    );
    changes.create(
        format!("src/mails/{name}.html"),
        "<p>Hello {{ email }}</p>\n".to_owned(),
    );
    let path = "src/mails/mod.rs";
    let lines = [format!("mod {name};"), format!("pub use {name}::{name};")];
    changes.change(path, add_module(&project.read(path)?, &lines));
    project.write(&changes)?;
    println!("\nSend it with `ctx.mailer.send_later(mails::{name}(&user)?)`.");
    Ok(())
}

pub fn migration(project: &Project, name: &str, fields: &[String]) -> Result<()> {
    let name = names::snake(name);
    if !is_name(&name) {
        bail!("{name:?} can't be the name of a migration. Use something like add_slug_to_posts");
    }
    let fields = Field::parse_all(fields)?;
    let table = |word: &str| {
        name.rsplit_once(word)
            .map(|(_, table)| quote(table))
            .with_context(|| format!("say which table, such as add_slug{word}posts"))
    };
    let add = |table: &str| {
        alter(
            table,
            fields.iter().map(|f| format!("ADD COLUMN {}", f.sql)),
        )
    };
    let remove = |table: &str| {
        let columns = fields
            .iter()
            .map(|f| format!("DROP COLUMN {}", quote(&f.column)));
        alter(table, columns)
    };
    let (up, down) = if fields.is_empty() {
        (
            "-- Write the change here.\n".to_owned(),
            "-- Write here how to undo it.\n".to_owned(),
        )
    } else if name.starts_with("add_") {
        let table = table("_to_")?;
        (add(&table), remove(&table))
    } else if name.starts_with("remove_") {
        let table = table("_from_")?;
        (remove(&table), add(&table))
    } else {
        bail!("only add_…_to_… and remove_…_from_… can have fields");
    };
    let mut changes = Changes::default();
    add_migration(project, &name, up, down, &mut changes)?;
    project.write(&changes)?;
    if !fields.is_empty() {
        println!(
            "\nNow change the model in src/models too, and then run `everyrust-api db migrate`."
        );
        if fields.iter().any(|f| !f.optional) && name.starts_with("add_") {
            println!("If the table has rows, the new columns need a DEFAULT in the SQL.");
        }
    }
    Ok(())
}

fn alter(table: &str, changes: impl Iterator<Item = String>) -> String {
    let changes: Vec<String> = changes.collect();
    format!("ALTER TABLE {table}\n    {};\n", changes.join(",\n    "))
}

fn add_migration(
    project: &Project,
    name: &str,
    up: String,
    down: String,
    changes: &mut Changes,
) -> Result<()> {
    let files = project.migrations()?;
    if files
        .iter()
        .any(|f| f.ends_with(&format!("_{name}.up.sql")))
    {
        bail!("there is a migration {name} already");
    }
    // Always after the last one, also if two are made in the same second.
    let last = files
        .iter()
        .filter_map(|f| f.split('_').next()?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    let now: u64 = Utc::now().format("%Y%m%d%H%M%S").to_string().parse()?;
    let version = now.max(last + 1);
    changes.create(format!("migrations/{version}_{name}.up.sql"), up);
    changes.create(format!("migrations/{version}_{name}.down.sql"), down);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(ToOwned::to_owned).collect()
    }

    #[test]
    fn a_failed_command_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("my-api");
        crate::new::create(&root, None).unwrap();
        let project = Project::at(&root);
        let all = || {
            let files = project.migrations().unwrap().len();
            (
                files,
                project.read("src/models/mod.rs").unwrap(),
                project.read("src/routes.rs").unwrap(),
            )
        };
        let before = all();
        for (name, fields) in [
            ("Post", "title:strin"),
            ("Post", "topic:references title:string"),
            ("Post", "user:references"),
            ("User", "name:string"),
            ("Page", "title:string"),
            ("9Lives", "title:string"),
        ] {
            assert!(
                scaffold(&project, name, &words(fields), false).is_err(),
                "{name} {fields}"
            );
        }
        assert_eq!(all(), before);

        scaffold(&project, "Post", &words("title user:references"), false).unwrap();
        assert!(scaffold(&project, "Post", &words("title"), false).is_err());
        let user = fs::read_to_string(root.join("src/models/user.rs")).unwrap();
        assert!(user.contains("#[has_many(posts: super::Post)]"));
        assert!(crate::new::create(&root, None).is_err());
    }

    #[test]
    fn a_migration_can_be_undone() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("my-api");
        crate::new::create(&root, None).unwrap();
        let project = Project::at(&root);
        migration(
            &project,
            "AddOrderToUsers",
            &words("order:int? nick:string:unique"),
        )
        .unwrap();
        let files = project.migrations().unwrap();
        let read = |end: &str| {
            let file = files.iter().find(|f| f.ends_with(end)).unwrap();
            project.read(&format!("migrations/{file}")).unwrap()
        };
        assert_eq!(
            read("add_order_to_users.up.sql"),
            "ALTER TABLE users\n    ADD COLUMN \"order\" integer,\n    ADD COLUMN nick text NOT NULL UNIQUE;\n"
        );
        assert_eq!(
            read("add_order_to_users.down.sql"),
            "ALTER TABLE users\n    DROP COLUMN \"order\",\n    DROP COLUMN nick;\n"
        );
        assert!(migration(&project, "change_users", &words("a:int")).is_err());
    }
}
