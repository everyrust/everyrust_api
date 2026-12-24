//! Mails. `ctx.mailer.send_later(…)` sends one after the answer.

mod password_reset;
mod welcome;

pub use password_reset::password_reset;
pub use welcome::welcome;
