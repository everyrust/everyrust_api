use everyrust_api::prelude::*;
use serde_json::json;

use crate::models::User;

pub fn {{ name }}(user: &User) -> Result<Mail> {
    Mail::template(
        &user.email,
        "{{ title }}",
        include_str!("{{ name }}.txt"),
        include_str!("{{ name }}.html"),
        json!({ "email": user.email }),
    )
}
