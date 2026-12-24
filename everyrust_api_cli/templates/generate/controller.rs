//! `/{{ path }}`
{%- if owned %}. Everyone has their own, and can't see those of others.
{%- elif public %}. Everyone can read and change them, also without a token.
{%- else %}. Everyone with an account can read and change them.
{%- endif %}

use everyrust_api::{Answer, prelude::*};

use crate::{% raw %}{{% endraw %}{% if not public %}auth::CurrentUser, {% endif %}models::{% raw %}{{% endraw %}{{ model }}, {{ model }}Input}};

pub fn routes() -> OpenApiRouter<Ctx> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(show, update, delete))
}

{% set user = "" if public else ("CurrentUser(user): CurrentUser," if owned else "CurrentUser(_user): CurrentUser,") -%}
{% set user_of_key = "" if public else "CurrentUser(user): CurrentUser," -%}
{% set key = "key.of_anyone()" if public else "key.of(user.id)" -%}
{% set query = "user." ~ table ~ "()" if owned else model ~ "::query()" -%}
{% set secure = "" if public else "\n    security((\"token\" = []))," -%}
{% set denied = "" if public else "\n        (status = 401, body = Problem)," -%}
/// List the {{ words_plural }}, newest first.
#[utoipa::path(
    get, path = "/{{ path }}", tag = "{{ path }}",
    params(Page),
    responses(
        (status = 200, body = Paged<{{ model }}>),{{ denied }}
    ),{{ secure }}
)]
async fn list(
    State(ctx): State<Ctx>,
    {{ user }}
    page: Page,
) -> Result<Json<Paged<{{ model }}>>> {
    let {{ table }} = {{ query }}
        .order_by({{ model }}::CREATED_AT.desc())
        .page(&ctx.db, page)
        .await?;
    Ok(Json({{ table }}))
}

/// Create a {{ words }}.
#[utoipa::path(
    post, path = "/{{ path }}", tag = "{{ path }}",
    params(IdempotencyKey),
    request_body = {{ model }}Input,
    responses(
        (status = 201, body = {{ model }}),{{ denied }}
        (status = 422, body = Problem),
    ),{{ secure }}
)]
async fn create(
    State(ctx): State<Ctx>,
    {{ user_of_key }}
    key: IdempotencyKey,
    Input(input): Input<{{ model }}Input>,
) -> Result<(StatusCode, Json<Answer>)> {
    let {{ name }} = once!(ctx.db, {{ key }}, async |tx| {
{%- if owned %}
        let new = (input.clone(), {{ model }}::USER_ID.set(user.id));
        {{ model }}::create(&mut *tx, new).await
{%- else %}
        {{ model }}::create(&mut *tx, input.clone()).await
{%- endif %}
    })?;
    Ok((StatusCode::CREATED, Json({{ name }})))
}

/// Show a {{ words }}.
#[utoipa::path(
    get, path = "/{{ path }}/{id}", tag = "{{ path }}",
    params(("id" = Uuid, Path)),
    responses(
        (status = 200, body = {{ model }}),{{ denied }}
        (status = 404, body = Problem),
    ),{{ secure }}
)]
async fn show(
    State(ctx): State<Ctx>,
    {{ user }}
    Id(id): Id,
) -> Result<Json<{{ model }}>> {
    Ok(Json({{ query }}.find(&ctx.db, id).await?))
}

/// Replace a {{ words }}.
#[utoipa::path(
    put, path = "/{{ path }}/{id}", tag = "{{ path }}",
    params(("id" = Uuid, Path), IdempotencyKey),
    request_body = {{ model }}Input,
    responses(
        (status = 200, body = {{ model }}),{{ denied }}
        (status = 404, body = Problem),
        (status = 422, body = Problem),
    ),{{ secure }}
)]
async fn update(
    State(ctx): State<Ctx>,
    {{ user_of_key }}
    Id(id): Id,
    key: IdempotencyKey,
    Input(input): Input<{{ model }}Input>,
) -> Result<Json<Answer>> {
    let {{ name }} = once!(ctx.db, {{ key }}, async |tx| {
        let {{ name }} = {{ query }}.find(&mut *tx, id).await?;
        {{ name }}.update(&mut *tx, input.clone()).await
    })?;
    Ok(Json({{ name }}))
}

/// Delete a {{ words }}.
#[utoipa::path(
    delete, path = "/{{ path }}/{id}", tag = "{{ path }}",
    params(("id" = Uuid, Path), IdempotencyKey),
    responses(
        (status = 204),{{ denied }}
        (status = 404, body = Problem),
    ),{{ secure }}
)]
async fn delete(
    State(ctx): State<Ctx>,
    {{ user_of_key }}
    Id(id): Id,
    key: IdempotencyKey,
) -> Result<StatusCode> {
    once!(ctx.db, {{ key }}, async |tx| {
        {{ query }}.find(&mut *tx, id).await?.delete(&mut *tx).await
    })?;
    Ok(StatusCode::NO_CONTENT)
}
