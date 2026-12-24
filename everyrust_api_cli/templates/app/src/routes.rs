use everyrust_api::prelude::*;

use crate::controllers;

pub fn routes() -> OpenApiRouter<Ctx> {
    OpenApiRouter::new().merge(controllers::auth::routes())
    // everyrust-api adds controllers above this line.
}
