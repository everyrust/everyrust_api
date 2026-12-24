//! `/{{ path }}`

use everyrust_api::prelude::*;

use crate::auth::CurrentUser;

pub fn routes() -> OpenApiRouter<Ctx> {
    OpenApiRouter::new().routes(routes!(show))
}

/// Say what this does.
#[utoipa::path(
    get, path = "/{{ path }}", tag = "{{ path }}",
    responses((status = 200, body = String), (status = 401, body = Problem)),
    security(("token" = [])),
)]
async fn show(CurrentUser(user): CurrentUser) -> Result<Json<String>> {
    Ok(Json(format!("Hello {}", user.email)))
}
