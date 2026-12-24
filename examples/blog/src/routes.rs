use everyrust_api::prelude::*;

use crate::controllers;

pub fn routes() -> OpenApiRouter<Ctx> {
    OpenApiRouter::new()
        .merge(controllers::auth::routes())
        .merge(controllers::posts::routes())
        .merge(controllers::comments::routes())
    // everyrust-api adds controllers above this line.
}
