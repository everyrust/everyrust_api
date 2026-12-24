use everyrust_api::prelude::*;
use serde_json::json;

use crate::models::User;

pub fn password_reset(user: &User, link: &str, minutes: i64) -> Result<Mail> {
    Mail::template(
        &user.email,
        "Choose a new password",
        include_str!("password_reset.txt"),
        include_str!("password_reset.html"),
        json!({ "link": link, "minutes": minutes }),
    )
}
