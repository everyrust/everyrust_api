use std::{
    fmt,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, anyhow};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, MultiPart, SinglePart},
};
use minijinja::Environment as Templates;
use serde::Serialize;

use crate::{Config, Environment, Result, Tasks};

/// A mail to one person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    pub text: String,
    pub html: Option<String>,
}

impl Mail {
    pub fn new(to: impl Into<String>, subject: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            to: to.into(),
            subject: subject.into(),
            text: text.into(),
            html: None,
        }
    }

    #[must_use]
    pub fn html(mut self, html: impl Into<String>) -> Self {
        self.html = Some(html.into());
        self
    }

    /// Fills two templates with `{{ name }}` in them. In the HTML, values are escaped.
    pub fn template(
        to: impl Into<String>,
        subject: impl Into<String>,
        text: &str,
        html: &str,
        values: impl Serialize,
    ) -> Result<Self> {
        let templates = Templates::new();
        let values = minijinja::Value::from(minijinja::value::Serde(values));
        let text = templates
            .render_named_str("mail.txt", text, values.clone())
            .context("the text of a mail can't be filled")?;
        let html = templates
            .render_named_str("mail.html", html, values)
            .context("the HTML of a mail can't be filled")?;
        Ok(Self::new(to, subject, text).html(html))
    }
}

/// Sends mails.
///
/// With an `SMTP_URL` it really sends. Without one, development writes mails to the log, tests
/// keep them, and production returns an error.
#[derive(Clone)]
pub struct Mailer {
    from: Mailbox,
    way: Way,
    tasks: Tasks,
}

#[derive(Clone)]
enum Way {
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
    Log,
    Keep(Arc<Mutex<Vec<Mail>>>),
    Nowhere,
}

impl fmt::Debug for Mailer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.way {
            Way::Smtp(_) => "Mailer(SMTP)",
            Way::Log => "Mailer(log)",
            Way::Keep(_) => "Mailer(test)",
            Way::Nowhere => "Mailer(none)",
        })
    }
}

impl Mailer {
    pub(crate) fn new(config: &Config, tasks: Tasks) -> Result<Self> {
        let from = config
            .mail
            .from
            .parse()
            .with_context(|| format!("MAIL_FROM is not an address: {:?}", config.mail.from))?;
        let way = match (&config.mail.smtp_url, config.environment) {
            // A test never sends a real mail.
            (_, Environment::Test) => Way::Keep(Arc::default()),
            (Some(url), _) => Way::Smtp(
                AsyncSmtpTransport::<Tokio1Executor>::from_url(url)
                    .context("SMTP_URL is not valid")?
                    .timeout(Some(Duration::from_secs(15)))
                    .build(),
            ),
            (None, Environment::Development) => Way::Log,
            (None, Environment::Production) => {
                tracing::warn!("there is no SMTP_URL, so the app can't send mails");
                Way::Nowhere
            }
        };
        Ok(Self { from, way, tasks })
    }

    /// Sends a mail, and waits until the mail server has it.
    pub async fn send(&self, mail: &Mail) -> Result<()> {
        match &self.way {
            Way::Smtp(smtp) => {
                smtp.send(self.message(mail)?)
                    .await
                    .context("the mail was not sent")?;
            }
            Way::Log => tracing::info!(
                "a mail, which is only sent if there is an SMTP_URL\n\nTo: {}\nSubject: {}\n\n{}\n",
                mail.to,
                mail.subject,
                mail.text
            ),
            Way::Keep(mails) => {
                self.message(mail)?;
                mails
                    .lock()
                    .expect("no test panicked here")
                    .push(mail.clone());
            }
            Way::Nowhere => return Err(anyhow!("there is no SMTP_URL to send mails with").into()),
        }
        Ok(())
    }

    /// Sends a mail after the response, and tries three times.
    ///
    /// The app finishes this before it stops, but a crash loses it.
    pub fn send_later(&self, mail: Mail) {
        let mailer = self.clone();
        self.tasks.spawn(async move {
            for wait in [1, 5, 0] {
                match mailer.send(&mail).await {
                    Ok(()) => return,
                    Err(error) if wait == 0 => {
                        tracing::error!(%error, subject = mail.subject, "gave up on a mail");
                    }
                    Err(error) => {
                        tracing::warn!(%error, subject = mail.subject, "a mail failed");
                        tokio::time::sleep(Duration::from_secs(wait)).await;
                    }
                }
            }
        });
    }

    /// The mails that a test sent.
    pub(crate) fn kept(&self) -> Vec<Mail> {
        match &self.way {
            Way::Keep(mails) => mails.lock().expect("no test panicked here").clone(),
            _ => Vec::new(),
        }
    }

    fn message(&self, mail: &Mail) -> Result<Message> {
        let to: Mailbox = mail.to.parse().context("the address is not valid")?;
        let message = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(&mail.subject);
        let message = match &mail.html {
            Some(html) => message.multipart(MultiPart::alternative_plain_html(
                mail.text.clone(),
                html.clone(),
            )),
            None => message.singlepart(SinglePart::plain(mail.text.clone())),
        };
        Ok(message.context("the mail is not valid")?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_escaped_only_in_html() {
        let mail = Mail::template(
            "a@example.com",
            "Hi",
            "Hi {{ name }}",
            "<p>Hi {{ name }}</p>",
            minijinja::context! { name => "<b>" },
        )
        .unwrap();
        assert_eq!(mail.text, "Hi <b>");
        assert_eq!(mail.html.unwrap(), "<p>Hi &lt;b&gt;</p>");
    }

    #[tokio::test]
    async fn an_address_can_not_add_headers() {
        let config = Config {
            environment: Environment::Test,
            ..Config::default()
        };
        let mailer = Mailer::new(&config, Tasks::default()).unwrap();
        let bad = Mail::new("a@example.com\r\nBcc: b@example.com", "Hi", "Hi");
        assert!(mailer.send(&bad).await.is_err());
        assert_eq!(mailer.kept().len(), 0);
    }
}
