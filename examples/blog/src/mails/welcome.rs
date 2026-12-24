use everyrust_api::prelude::*;
use serde_json::json;

use crate::models::User;

pub fn welcome(user: &User) -> Result<Mail> {
    Mail::template(
        &user.email,
        "Welcome",
        include_str!("welcome.txt"),
        include_str!("welcome.html"),
        json!({ "email": user.email }),
    )
}
