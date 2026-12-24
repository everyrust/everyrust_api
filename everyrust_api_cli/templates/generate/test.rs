mod common;

{% if full or not public -%}
use common::{app{% if not public and full %}, sign_up{% endif %}};
{% endif -%}
use everyrust_api::orm::Db;
{% if full -%}
use serde_json::{Value, json};

fn input() -> Value {
    json!({ {%- for f in inputs %} "{{ f.column }}": {{ f.sample }},{% endfor %} })
}

#[sqlx::test]
async fn creates_shows_changes_and_deletes(db: Db) {
    let app = app(db);
{%- if not public %}
    let app = sign_up(&app, "ann@example.com").await;
{%- endif %}
    let made = app.post("/{{ path }}", input()).await.assert_status(201);
    let path = format!("/{{ path }}/{}", made.value()["id"].as_str().unwrap());

    let shown = app.get(&path).await.assert_status(200);
    assert_eq!(shown.value(), made.value());
    let list = app.get("/{{ path }}").await.assert_status(200).value();
    assert_eq!(list["total"], 1);

    app.put(&path, input()).await.assert_status(200);
    app.delete(&path).await.assert_status(204);
    app.get(&path).await.assert_status(404);
}

#[sqlx::test]
async fn is_done_only_once_for_each_key(db: Db) {
    let app = app(db);
{%- if not public %}
    let app = sign_up(&app, "ann@example.com").await;
{%- endif %}
    let again = app.key("a random text");
    let made = again.post("/{{ path }}", input()).await.assert_status(201);
    let same = again.post("/{{ path }}", input()).await.assert_status(201);
    assert_eq!(same.value(), made.value());
    assert_eq!(app.get("/{{ path }}").await.value()["total"], 1);
}
{% if owned %}
#[sqlx::test]
async fn others_can_not_reach_it(db: Db) {
    let app = app(db);
    let ann = sign_up(&app, "ann@example.com").await;
    let bob = sign_up(&app, "bob@example.com").await;
    let made = ann.post("/{{ path }}", input()).await.assert_status(201);
    let path = format!("/{{ path }}/{}", made.value()["id"].as_str().unwrap());

    bob.get(&path).await.assert_status(404);
    bob.put(&path, input()).await.assert_status(404);
    bob.delete(&path).await.assert_status(404);
    assert_eq!(bob.get("/{{ path }}").await.value()["total"], 0);
    ann.get(&path).await.assert_status(200);
}
{% endif -%}
{% else %}
// A {{ words }} belongs to something else, so a test for creating one has to make that first.
{% endif -%}
{% if not public %}
#[sqlx::test]
async fn needs_a_token(db: Db) {
    app(db).get("/{{ path }}").await.assert_status(401);
}
{% elif not full %}
#[sqlx::test]
async fn lists(db: Db) {
    common::app(db).get("/{{ path }}").await.assert_status(200);
}
{% endif -%}
