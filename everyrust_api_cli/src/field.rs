use anyhow::{Result, bail};
use everyrust_api_names as names;
use serde::Serialize;

/// A field of a model, as the templates use it.
#[derive(Debug, Clone, Serialize)]
pub struct Field {
    /// The name in Rust and in the database.
    pub column: String,
    pub rust: String,
    /// The line in `CREATE TABLE`.
    pub sql: String,
    /// What is in `#[validate(…)]`.
    pub validate: Option<&'static str>,
    /// A value for tests, as JSON.
    pub sample: &'static str,
    /// The model that it belongs to.
    pub references: Option<String>,
    pub optional: bool,
}

const SHORT: Option<&str> = Some("length(min = 1, max = 255)");
const LONG: Option<&str> = Some("length(min = 1, max = 50000)");

const TAKEN: &[&str] = &["id", "created_at", "updated_at"];

/// Words that can't be a name in Rust.
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

pub fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !KEYWORDS.contains(&name)
        // Postgres cuts longer names.
        && name.len() <= 40
}

impl Field {
    /// Reads `title:string?:unique`.
    pub fn parse(text: &str) -> Result<Self> {
        let mut parts = text.split(':');
        let name = parts.next().unwrap_or_default();
        let kind = parts.next().unwrap_or("string");
        let unique = match parts.next() {
            None => false,
            Some("unique") => true,
            Some(other) => bail!("{other} in {text} is not known. Only unique can be there"),
        };
        if parts.next().is_some() {
            bail!("{text} has too many parts. Write it like title:string:unique");
        }
        if KEYWORDS.contains(&name) {
            bail!("{name} is a word of Rust. Use another one, such as {name}_name or kind");
        }
        if !is_name(name) {
            bail!("{name:?} can't be a name. Write it like first_name");
        }
        if TAKEN.contains(&name) {
            bail!("every model has {name} already");
        }
        let (kind, optional) = kind
            .strip_suffix('?')
            .map_or((kind, false), |kind| (kind, true));

        let (rust, sql, validate, sample) = match kind {
            "string" => ("String", "text", SHORT, "\"Example\""),
            "text" => ("String", "text", LONG, "\"A longer example\""),
            "email" => (
                "String",
                "text",
                Some("email, length(max = 254)"),
                "\"someone@example.com\"",
            ),
            "url" => (
                "String",
                "text",
                Some("url, length(max = 2048)"),
                "\"https://example.com\"",
            ),
            "int" | "integer" => ("i32", "integer", None, "1"),
            "bigint" => ("i64", "bigint", None, "1"),
            "float" => ("f64", "double precision", None, "1.5"),
            "bool" | "boolean" => ("bool", "boolean", None, "true"),
            "date" => ("NaiveDate", "date", None, "\"2026-01-31\""),
            "datetime" => (
                "DateTime<Utc>",
                "timestamptz",
                None,
                "\"2026-01-31T12:00:00Z\"",
            ),
            "uuid" => (
                "Uuid",
                "uuid",
                None,
                "\"018f0000-0000-7000-8000-000000000000\"",
            ),
            "json" => ("serde_json::Value", "jsonb", None, "{ \"example\": 1 }"),
            "references" => ("Uuid", "uuid", None, "null"),
            _ => bail!(
                "{kind} is not a type. There are string, text, email, url, int, bigint, float, bool, date, datetime, uuid, json and references"
            ),
        };
        let is_reference = kind == "references";
        let (column, references) = if is_reference {
            let one = name.strip_suffix("_id").unwrap_or(name);
            (format!("{one}_id"), Some(names::model(one)))
        } else {
            (name.to_owned(), None)
        };
        let mut line = format!("{} {sql}", quote(&column));
        if !optional {
            line += " NOT NULL";
        }
        if unique {
            line += " UNIQUE";
        }
        if let Some(model) = &references {
            let table = quote(&names::table(model));
            // Rows go away with what they belong to.
            line = format!("{line} REFERENCES {table} (id) ON DELETE CASCADE");
        }
        Ok(Self {
            column,
            rust: if optional {
                format!("Option<{rust}>")
            } else {
                rust.to_owned()
            },
            sql: line,
            validate,
            sample,
            references,
            optional,
        })
    }

    pub fn parse_all(texts: &[String]) -> Result<Vec<Self>> {
        let mut fields: Vec<Self> = Vec::new();
        for text in texts {
            let field = Self::parse(text)?;
            if fields.iter().any(|f| f.column == field.column) {
                bail!("{} is there twice", field.column);
            }
            fields.push(field);
        }
        Ok(fields)
    }
}

/// Some names, such as `order`, mean something in SQL.
pub fn quote(name: &str) -> String {
    const SQL: &[&str] = &[
        "all",
        "analyse",
        "analyze",
        "and",
        "any",
        "array",
        "asc",
        "both",
        "case",
        "cast",
        "check",
        "collate",
        "column",
        "constraint",
        "create",
        "default",
        "desc",
        "distinct",
        "end",
        "except",
        "fetch",
        "foreign",
        "from",
        "grant",
        "group",
        "having",
        "initially",
        "intersect",
        "into",
        "lateral",
        "leading",
        "limit",
        "not",
        "null",
        "offset",
        "on",
        "only",
        "or",
        "order",
        "placing",
        "primary",
        "references",
        "returning",
        "select",
        "some",
        "symmetric",
        "table",
        "then",
        "to",
        "trailing",
        "union",
        "unique",
        "user",
        "using",
        "variadic",
        "when",
        "window",
        "with",
    ];
    if SQL.contains(&name) {
        format!("\"{name}\"")
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Field {
        Field::parse(text).unwrap()
    }

    #[test]
    fn reads_fields() {
        assert_eq!(read("title").sql, "title text NOT NULL");
        assert_eq!(read("title:string?").rust, "Option<String>");
        assert_eq!(read("title:string?").sql, "title text");
        assert_eq!(read("slug:string:unique").sql, "slug text NOT NULL UNIQUE");
        assert_eq!(read("order:int").sql, "\"order\" integer NOT NULL");
        let field = read("blog_post:references");
        assert_eq!(field.column, "blog_post_id");
        assert_eq!(field.references.as_deref(), Some("BlogPost"));
        assert!(field.sql.contains("REFERENCES blog_posts (id)"));
    }

    #[test]
    fn refuses_what_would_not_work() {
        for text in [
            "id:uuid",
            "type:string",
            "Title:string",
            "a b:string",
            "a:nothing",
            "a:string:big",
            "a:string:unique:x",
            "",
            "a;drop:string",
        ] {
            assert!(Field::parse(text).is_err(), "{text}");
        }
        assert!(Field::parse_all(&["a:int".into(), "a:text".into()]).is_err());
    }
}
