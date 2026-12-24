mod common;

use common::app;
use everyrust_api::orm::Db;

// A comment belongs to something else, so a test for creating one has to make that first.

#[sqlx::test]
async fn needs_a_token(db: Db) {
    app(db).get("/comments").await.assert_status(401);
}
