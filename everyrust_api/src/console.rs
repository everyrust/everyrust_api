use std::fmt::Write;

use anyhow::{Context, anyhow, bail};
use everyrust_api_names as names;
use rustyline::{DefaultEditor, error::ReadlineError};
use serde_json::{Map, Value};
use sqlx::{AssertSqlSafe, PgConnection, Postgres, QueryBuilder, Row};
use uuid::Uuid;

use crate::{Result, orm::Db};

const HELP: &str = "\
  tables                            the models
  Post                              the columns of a model
  Post.all                          the first 20 rows
  Post.first  Post.last  Post.count
  Post.find(\"0198…\")
  Post.where(title: \"Hi\", likes: 3)  also .count, .first, .last, .limit(5)
  Post.create(title: \"Hi\")
  Post.update(\"0198…\", title: \"Hello\")
  Post.delete(\"0198…\")
  sql SELECT …
  exit

  It changes the database directly, without the rules of the app.";

/// Looks at the data of an app. It is not Rust, but a few commands like those of a model.
#[derive(Debug, Clone)]
pub struct Console {
    db: Db,
    write: bool,
}

#[derive(Debug, PartialEq)]
struct Call {
    name: String,
    id: Option<String>,
    fields: Vec<(String, Value)>,
}

struct Column {
    name: String,
    kind: String,
}

impl Console {
    pub const fn new(db: Db, write: bool) -> Self {
        Self { db, write }
    }

    pub(crate) async fn run(self, app: &str, environment: &str) -> Result<()> {
        println!("{app} in {environment}. `help` says what you can do.");
        if !self.write {
            println!("You can only look. Start with --write to change something.");
        }
        let mut editor = DefaultEditor::new().context("this needs a terminal")?;
        loop {
            // Waiting for the keyboard must not block the connections.
            let read = tokio::task::spawn_blocking(move || {
                let line = editor.readline("> ");
                (editor, line)
            });
            let (back, line) = read.await.context("could not read a line")?;
            editor = back;
            match line {
                Ok(line) if matches!(line.trim(), "exit" | "quit") => return Ok(()),
                Ok(line) if line.trim().is_empty() => {}
                Ok(line) => {
                    editor.add_history_entry(&line).ok();
                    match self.execute(&line).await {
                        Ok(text) => println!("{text}"),
                        Err(error) => println!("error: {error:#}"),
                    }
                }
                Err(ReadlineError::Interrupted) => {}
                Err(ReadlineError::Eof) => return Ok(()),
                Err(error) => return Err(anyhow!(error).into()),
            }
        }
    }

    /// Runs one line, and returns what to show.
    pub async fn execute(&self, line: &str) -> anyhow::Result<String> {
        let line = line.trim();
        let mut tx = self.db.begin().await?;
        if !self.write {
            sqlx::query("SET TRANSACTION READ ONLY")
                .execute(&mut *tx)
                .await?;
        }
        let text = match line {
            "help" => HELP.to_owned(),
            "tables" => tables(&mut tx).await?,
            _ => match line.split_once(char::is_whitespace) {
                Some((word, sql)) if word.eq_ignore_ascii_case("sql") => {
                    raw(&mut tx, sql.trim().trim_end_matches(';')).await?
                }
                _ => model(&mut tx, line).await?,
            },
        };
        tx.commit().await?;
        Ok(text)
    }
}

async fn tables(db: &mut PgConnection) -> anyhow::Result<String> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables
         WHERE table_schema = current_schema() AND table_name <> '_sqlx_migrations'
         ORDER BY 1",
    )
    .fetch_all(db)
    .await?;
    Ok(tables
        .iter()
        .map(|table| names::model(table))
        .collect::<Vec<_>>()
        .join("\n"))
}

async fn raw(db: &mut PgConnection, sql: &str) -> anyhow::Result<String> {
    let word = sql.split_whitespace().next().unwrap_or_default();
    if ["select", "with", "values", "table"].contains(&word.to_lowercase().as_str()) {
        let sql = format!("SELECT to_jsonb(q) FROM ({sql}) q");
        let rows: Vec<Value> = sqlx::query_scalar(AssertSqlSafe(sql)).fetch_all(db).await?;
        return show(rows);
    }
    let done = sqlx::query(AssertSqlSafe(sql.to_owned()))
        .execute(db)
        .await?;
    Ok(format!("{} rows", done.rows_affected()))
}

async fn columns(db: &mut PgConnection, table: &str) -> anyhow::Result<Vec<Column>> {
    let rows = sqlx::query(
        "SELECT column_name::text, udt_name::text FROM information_schema.columns
         WHERE table_schema = current_schema() AND table_name = $1 ORDER BY ordinal_position",
    )
    .bind(table)
    .fetch_all(db)
    .await?;
    Ok(rows
        .iter()
        .map(|row| Column {
            name: row.get(0),
            kind: row.get(1),
        })
        .collect())
}

/// Values are parameters. Names are only those that the database has.
struct Statement<'a> {
    sql: QueryBuilder<Postgres>,
    columns: &'a [Column],
}

impl Statement<'_> {
    fn column(&self, name: &str) -> anyhow::Result<&Column> {
        self.columns
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| anyhow!("there is no column {name}"))
    }

    fn value(&mut self, name: &str, value: &Value) -> anyhow::Result<()> {
        let kind = self.column(name)?.kind.clone();
        let text = match value {
            Value::Null => None,
            Value::String(text) if !matches!(kind.as_str(), "json" | "jsonb") => Some(text.clone()),
            other => Some(other.to_string()),
        };
        self.sql.push("CAST(").push_bind(text);
        self.sql.push(format!("::text AS \"{kind}\")"));
        Ok(())
    }

    fn conditions(&mut self, fields: &[(String, Value)]) -> anyhow::Result<()> {
        for (i, (name, value)) in fields.iter().enumerate() {
            self.column(name)?;
            self.sql.push(if i == 0 { " WHERE " } else { " AND " });
            self.sql.push(format!("\"{name}\""));
            if value.is_null() {
                self.sql.push(" IS NULL");
            } else {
                self.sql.push(" = ");
                self.value(name, value)?;
            }
        }
        Ok(())
    }

    async fn rows(mut self, db: &mut PgConnection) -> anyhow::Result<Vec<Value>> {
        Ok(self.sql.build_query_scalar().fetch_all(db).await?)
    }
}

async fn model(db: &mut PgConnection, line: &str) -> anyhow::Result<String> {
    let mut calls = parse(line)?.into_iter();
    let model = calls.next().context("write the name of a model")?.name;
    let table = names::table(&names::model(&model));
    let columns = columns(db, &table).await?;
    if columns.is_empty() {
        bail!("there is no model {model}. `tables` lists them, and `help` says more");
    }
    let calls: Vec<Call> = calls.collect();
    let Some(first) = calls.first() else {
        return Ok(columns
            .iter()
            .map(|c| format!("{}: {}", c.name, c.kind))
            .collect::<Vec<_>>()
            .join("\n"));
    };
    let mut statement = Statement {
        sql: QueryBuilder::new(""),
        columns: &columns,
    };
    match first.name.as_str() {
        "create" | "update" | "delete" => {
            if calls.len() > 1 {
                bail!("nothing can come after {}", first.name);
            }
            write_row(&mut statement, &table, first)?;
            let rows = statement.rows(db).await?;
            if rows.is_empty() {
                bail!("not found");
            }
            show(rows)
        }
        _ => read_rows(db, statement, &table, &calls).await,
    }
}

fn write_row(statement: &mut Statement, table: &str, call: &Call) -> anyhow::Result<()> {
    let has = |name: &str| statement.columns.iter().any(|c| c.name == name);
    let mut fields = call.fields.clone();
    let id = vec![(
        "id".to_owned(),
        Value::String(call.id.clone().unwrap_or_default()),
    )];
    match call.name.as_str() {
        "create" => {
            if has("id") && !fields.iter().any(|(name, _)| name == "id") {
                fields.push(("id".to_owned(), Uuid::now_v7().to_string().into()));
            }
            statement.sql.push(format!("INSERT INTO \"{table}\" ("));
            for (i, (name, _)) in fields.iter().enumerate() {
                statement.column(name)?;
                let comma = if i > 0 { ", " } else { "" };
                statement.sql.push(format!("{comma}\"{name}\""));
            }
            statement.sql.push(") VALUES (");
            for (i, (name, value)) in fields.iter().enumerate() {
                if i > 0 {
                    statement.sql.push(", ");
                }
                statement.value(name, value)?;
            }
            statement.sql.push(")");
        }
        "update" => {
            call.id.as_ref().context("update needs an id first")?;
            if fields.is_empty() {
                bail!("update needs something to change");
            }
            let touch = has("updated_at") && !fields.iter().any(|(n, _)| n == "updated_at");
            statement.sql.push(format!("UPDATE \"{table}\" SET "));
            for (i, (name, value)) in fields.iter().enumerate() {
                statement.column(name)?;
                let comma = if i > 0 { ", " } else { "" };
                statement.sql.push(format!("{comma}\"{name}\" = "));
                statement.value(name, value)?;
            }
            if touch {
                statement.sql.push(", \"updated_at\" = now()");
            }
            statement.conditions(&id)?;
        }
        _ => {
            call.id.as_ref().context("delete needs an id")?;
            statement.sql.push(format!("DELETE FROM \"{table}\""));
            statement.conditions(&id)?;
        }
    }
    statement
        .sql
        .push(format!(" RETURNING to_jsonb(\"{table}\")"));
    Ok(())
}

async fn read_rows(
    db: &mut PgConnection,
    mut statement: Statement<'_>,
    table: &str,
    calls: &[Call],
) -> anyhow::Result<String> {
    let mut fields = Vec::new();
    let mut limit = 20;
    let mut last = false;
    let mut count = false;
    for call in calls {
        match call.name.as_str() {
            "all" => {}
            "where" => fields.extend(call.fields.iter().cloned()),
            "find" => {
                let id = call.id.clone().context("find needs an id")?;
                fields.push(("id".to_owned(), Value::String(id)));
            }
            "first" => limit = 1,
            "last" => (limit, last) = (1, true),
            "count" => count = true,
            "limit" => {
                limit = call
                    .id
                    .as_deref()
                    .and_then(|n| n.parse::<u32>().ok())
                    .context("limit needs a number")?;
            }
            other => bail!("{other} is not known. `help` says what is"),
        }
    }
    if count {
        statement
            .sql
            .push(format!("SELECT to_jsonb(count(*)) FROM \"{table}\""));
        statement.conditions(&fields)?;
        let rows = statement.rows(db).await?;
        return Ok(rows.first().map(ToString::to_string).unwrap_or_default());
    }
    statement
        .sql
        .push(format!("SELECT to_jsonb(t) FROM \"{table}\" t"));
    statement.conditions(&fields)?;
    if statement.column("id").is_ok() {
        let way = if last { " DESC" } else { "" };
        statement.sql.push(format!(" ORDER BY \"id\"{way}"));
    }
    statement.sql.push(format!(" LIMIT {limit}"));
    show(statement.rows(db).await?)
}

fn show(rows: Vec<Value>) -> anyhow::Result<String> {
    if rows.is_empty() {
        return Ok("nothing".to_owned());
    }
    let mut text = String::new();
    for mut row in rows {
        if let Value::Object(fields) = &mut row {
            hide(fields);
        }
        writeln!(text, "{}", serde_json::to_string_pretty(&row)?)?;
    }
    Ok(text.trim_end().to_owned())
}

/// Hashes of passwords and tokens don't belong on a screen.
fn hide(fields: &mut Map<String, Value>) {
    for (name, value) in fields {
        if !value.is_null() && (name.ends_with("_hash") || name.ends_with("_digest")) {
            *value = "[hidden]".into();
        }
    }
}

/// Reads `Post.where(title: "Hi").first`.
fn parse(line: &str) -> anyhow::Result<Vec<Call>> {
    let mut calls = Vec::new();
    let mut rest = line.trim();
    loop {
        let (name, after) = word(rest)?;
        let mut call = Call {
            name: name.to_owned(),
            id: None,
            fields: Vec::new(),
        };
        rest = after.trim_start();
        if let Some(inside) = rest.strip_prefix('(') {
            rest = arguments(inside, &mut call)?.trim_start();
        }
        calls.push(call);
        if rest.is_empty() {
            return Ok(calls);
        }
        rest = rest
            .strip_prefix('.')
            .ok_or_else(|| anyhow!("did not expect {rest:?}. `help` says what is possible"))?
            .trim_start();
    }
}

fn word(text: &str) -> anyhow::Result<(&str, &str)> {
    let end = text
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(text.len());
    if end == 0 {
        bail!("expected a name, and got {text:?}");
    }
    Ok(text.split_at(end))
}

/// Reads up to the `)`, and returns what comes after it.
fn arguments<'a>(mut rest: &'a str, call: &mut Call) -> anyhow::Result<&'a str> {
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix(')') {
            return Ok(after);
        }
        let named = word(rest).ok().and_then(|(name, after)| {
            let after = after.trim_start().strip_prefix(':')?;
            Some((name, after.trim_start()))
        });
        if let Some((name, after)) = named {
            let (value, after) = literal(after)?;
            call.fields.push((name.to_owned(), value));
            rest = after;
        } else {
            let (value, after) = literal(rest)?;
            if call.id.is_some() || !call.fields.is_empty() {
                bail!("write it as name: value");
            }
            call.id = Some(match value {
                Value::String(text) => text,
                other => other.to_string(),
            });
            rest = after;
        }
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix(',') {
            rest = after;
        } else if !rest.starts_with(')') {
            bail!("a , or a ) is missing");
        }
    }
}

/// Reads one JSON value from the start.
fn literal(text: &str) -> anyhow::Result<(Value, &str)> {
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<Value>();
    // A number or a word can be right before a `)`, which JSON does not allow.
    if let Some(Ok(value)) = values.next() {
        let end = values.byte_offset();
        return Ok((value, &text[end..]));
    }
    let end = text.find([',', ')']).unwrap_or(text.len());
    let value = serde_json::from_str(text[..end].trim())
        .map_err(|_| anyhow!("{:?} is not a value. Texts need \"quotes\"", &text[..end]))?;
    Ok((value, &text[end..]))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_calls() {
        let calls = parse(r#"Post.where(title: "a, (b)", likes: 3, ok: true).limit(5)"#).unwrap();
        assert_eq!(calls.len(), 3);
        assert_eq!(
            calls[1].fields,
            [
                ("title".to_owned(), json!("a, (b)")),
                ("likes".to_owned(), json!(3)),
                ("ok".to_owned(), json!(true)),
            ]
        );
        assert_eq!(calls[2].id.as_deref(), Some("5"));
        let calls = parse(r#"Post.update("x", tags: {"a": [1]}, note: null)"#).unwrap();
        assert_eq!(calls[1].id.as_deref(), Some("x"));
        assert_eq!(calls[1].fields[0].1, json!({"a": [1]}));
    }

    #[test]
    fn says_what_is_wrong() {
        for line in [
            "",
            "Post.",
            "Post.find(abc)",
            "Post.where(a: 1",
            "Post; drop",
            "Post.find(1 2)",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }
}
