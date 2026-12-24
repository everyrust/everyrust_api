use std::{env, fmt, path::Path, str::FromStr};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use toml::{Table, Value};

/// Where the app runs. The variable `APP_ENV` says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Environment {
    #[default]
    Development,
    Test,
    Production,
}

impl Environment {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Test => "test",
            Self::Production => "production",
        }
    }

    pub fn is_production(self) -> bool {
        self == Self::Production
    }
}

impl FromStr for Environment {
    type Err = anyhow::Error;

    fn from_str(name: &str) -> Result<Self> {
        Ok(match name {
            "development" => Self::Development,
            "test" => Self::Test,
            "production" => Self::Production,
            _ => bail!("APP_ENV is {name:?}, and can be development, test or production"),
        })
    }
}

/// The settings of the app.
///
/// Every setting has a default. `config.toml` can change it, also for one environment only
/// (`[production.server]`). Secrets and what depends on the server come from variables, which
/// win over the file: `DATABASE_URL`, `REDIS_URL`, `SMTP_URL`, `MAIL_FROM`, `APP_URL`, `HOST`
/// and `PORT`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    #[serde(skip)]
    pub environment: Environment,
    pub server: Server,
    pub database: Database,
    pub auth: Auth,
    pub cache: CacheConfig,
    pub rate_limit: RateLimitConfig,
    pub mail: MailConfig,
}

const LOCAL_URL: &str = "http://localhost:3000";

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    pub host: String,
    pub port: u16,
    /// Where people open the app, for links in mails.
    pub url: String,
    /// The largest body of a request, in bytes.
    pub body_limit: usize,
    /// Seconds until a request is stopped.
    pub timeout: u64,
    /// Websites that can call the API from a browser, such as `https://example.com`.
    pub cors_origins: Vec<String>,
    /// How many proxies are in front of the app. They add the client's address to
    /// `X-Forwarded-For`. With 0 the header is ignored, because anyone can send it.
    pub trusted_proxies: usize,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_owned(),
            port: 3000,
            url: LOCAL_URL.to_owned(),
            body_limit: 1024 * 1024,
            timeout: 30,
            cors_origins: Vec::new(),
            trusted_proxies: 0,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Database {
    #[serde(skip)]
    pub url: String,
    pub max_connections: u32,
    /// Seconds to wait for a free connection.
    pub acquire_timeout: u64,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            url: String::new(),
            max_connections: 10,
            acquire_timeout: 5,
        }
    }
}

impl fmt::Debug for Database {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The URL has a password.
        f.debug_struct("Database")
            .field("max_connections", &self.max_connections)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Auth {
    /// Days until people have to sign in again.
    pub session_days: u32,
}

impl Default for Auth {
    fn default() -> Self {
        Self { session_days: 30 }
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CacheConfig {
    /// Without a URL, the cache is in the memory of the app.
    #[serde(skip)]
    pub redis_url: Option<String>,
}

impl fmt::Debug for CacheConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CacheConfig")
            .field("redis", &self.redis_url.is_some())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RateLimitConfig {
    pub enabled: bool,
    /// Requests of one client in a minute, to all paths together.
    pub per_minute: u32,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            per_minute: 300,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MailConfig {
    pub from: String,
    /// Such as `smtps://user:password@smtp.example.com`.
    #[serde(skip)]
    pub smtp_url: Option<String>,
}

impl Default for MailConfig {
    fn default() -> Self {
        Self {
            from: "app@localhost".to_owned(),
            smtp_url: None,
        }
    }
}

impl fmt::Debug for MailConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailConfig")
            .field("from", &self.from)
            .field("smtp", &self.smtp_url.is_some())
            .finish()
    }
}

impl Config {
    /// Reads `.env`, `config.toml` and the variables.
    pub fn load() -> Result<Self> {
        // A server has real variables. A file that was copied by mistake doesn't count there.
        if env::var("APP_ENV").as_deref() != Ok("production") {
            dotenvy::dotenv().ok();
        }
        let environment = variable("APP_ENV")
            .map(|name| name.parse())
            .transpose()?
            .unwrap_or_default();
        let file = Path::new("config.toml");
        let text = if file.exists() {
            std::fs::read_to_string(file).context("could not read config.toml")?
        } else {
            String::new()
        };
        let mut config = Self::parse(&text, environment)?;
        config.read_variables(variable)?;
        Ok(config)
    }

    fn parse(text: &str, environment: Environment) -> Result<Self> {
        let mut base: Table = text.parse().context("config.toml is not valid")?;
        let mut special = Table::new();
        for each in [
            Environment::Development,
            Environment::Test,
            Environment::Production,
        ] {
            if let Some(Value::Table(table)) = base.remove(each.name())
                && each == environment
            {
                special = table;
            }
        }
        merge(&mut base, special);
        let mut config: Self = base.try_into().context("config.toml is not valid")?;
        config.environment = environment;
        Ok(config)
    }

    fn read_variables(&mut self, get: impl Fn(&str) -> Option<String>) -> Result<()> {
        if let Some(url) = get("DATABASE_URL") {
            self.database.url = url;
        }
        if let Some(host) = get("HOST") {
            self.server.host = host;
        }
        if let Some(port) = get("PORT") {
            self.server.port = port.parse().context("PORT is not a number")?;
        }
        if let Some(url) = get("APP_URL") {
            url.trim_end_matches('/').clone_into(&mut self.server.url);
        } else if self.server.url == LOCAL_URL {
            self.server.url = format!("http://localhost:{}", self.server.port);
        }
        if let Some(from) = get("MAIL_FROM") {
            self.mail.from = from;
        }
        self.cache.redis_url = get("REDIS_URL");
        self.mail.smtp_url = get("SMTP_URL");
        Ok(())
    }
}

fn variable(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

fn merge(base: &mut Table, over: Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(base)), Value::Table(over)) => merge(base, over),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "
        [server]
        port = 4000
        timeout = 10
        [production.server]
        timeout = 60
    ";

    #[test]
    fn an_environment_changes_only_what_it_says() {
        let config = Config::parse(FILE, Environment::Production).unwrap();
        assert_eq!((config.server.port, config.server.timeout), (4000, 60));
        let config = Config::parse(FILE, Environment::Development).unwrap();
        assert_eq!((config.server.port, config.server.timeout), (4000, 10));
    }

    #[test]
    fn a_wrong_name_is_an_error() {
        assert!(Config::parse("[server]\nprot = 1", Environment::Test).is_err());
    }

    #[test]
    fn variables_win_and_secrets_are_not_shown() {
        let mut config = Config::parse(FILE, Environment::Test).unwrap();
        config
            .read_variables(|name| match name {
                "PORT" => Some("5000".to_owned()),
                "DATABASE_URL" => Some("postgres://me:secret@db/app".to_owned()),
                "SMTP_URL" => Some("smtps://me:secret@mail".to_owned()),
                _ => None,
            })
            .unwrap();
        assert_eq!(config.server.port, 5000);
        assert!(!format!("{config:?}").contains("secret"));
    }
}
