mod common;

use common::{CHANGES, MIGRATOR, TestApi, User};
use everyrust_api::{
    changes::{Feed, Row},
    prelude::*,
    sqlx,
    testing::TestApp,
};
use serde_json::{Value, json};

async fn users(db: &Db) -> (Uuid, Uuid) {
    let ann = User::create(db, User::NAME.set("ann")).await.unwrap();
    let bob = User::create(db, User::NAME.set("bob")).await.unwrap();
    (ann.id, bob.id)
}

/// What changed since `cursor`, as `(kind, id, fields)`.
async fn feed(app: &TestApp, cursor: Option<&str>) -> Feed {
    let path = cursor.map_or_else(|| "/changes".to_owned(), |c| format!("/changes?since={c}"));
    app.get(&path).await.assert_status(200).json()
}

fn ids(feed: &Feed) -> Vec<(&str, bool)> {
    let rows = feed.changes.iter();
    rows.map(|row| (row.id.as_str(), row.deleted)).collect()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_device_gets_only_what_changed_since_the_last_time(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let (phone, tablet) = (app.token("ann").key("1"), app.token("ann"));
    let rice = json!({ "kind": "product", "id": "rice", "fields": { "name": "Rice", "stock": 5 } });
    let row: Row = phone
        .post("/changes", &rice)
        .await
        .assert_status(200)
        .json();
    assert_eq!(row.fields["stock"], 5);
    let tea = json!({ "kind": "product", "id": "tea", "fields": { "name": "Tea" } });
    app.token("ann").key("2").post("/changes", &tea).await;

    let first = feed(&tablet, None).await;
    assert_eq!(ids(&first), [("rice", false), ("tea", false)]);
    assert!(!first.more);
    assert_eq!(feed(&tablet, Some(&first.cursor)).await.changes, []);

    let less = json!({ "kind": "product", "id": "rice", "fields": { "stock": 4 } });
    app.token("ann").key("3").post("/changes", &less).await;
    let second = feed(&tablet, Some(&first.cursor)).await;
    assert_eq!(ids(&second), [("rice", false)]);
    let fields = &second.changes[0].fields;
    assert_eq!(
        Value::Object(fields.clone()),
        json!({ "name": "Rice", "stock": 4 })
    );

    // Bob has rows of his own.
    assert_eq!(feed(&app.token("bob"), None).await.changes, []);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_removed_row_comes_as_removed_and_stays_removed(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let ann = |key: &str| app.token("ann").key(key);
    let rice = json!({ "kind": "product", "id": "rice", "fields": { "name": "Rice" } });
    ann("1").post("/changes", &rice).await;
    let cursor = feed(&app.token("ann"), None).await.cursor;
    let gone = json!({ "kind": "product", "id": "rice", "deleted": true });
    ann("2").post("/changes", &gone).await.assert_status(200);
    let removed = feed(&app.token("ann"), Some(&cursor)).await;
    assert_eq!(ids(&removed), [("rice", true)]);
    assert!(removed.changes[0].fields.is_empty());

    // A device that didn't know yet changes it. That comes too late.
    let row: Row = ann("3").post("/changes", &rice).await.json();
    assert!(row.deleted);
    let again = feed(&app.token("ann"), Some(&removed.cursor)).await;
    assert_eq!(ids(&again), [("rice", true)]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_change_that_comes_twice_is_done_once(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let rice = json!({ "kind": "product", "id": "rice", "fields": { "stock": 5 } });
    let first = app.token("ann").key("k").post("/changes", &rice).await;
    let again = app.token("ann").key("k").post("/changes", &rice).await;
    assert_eq!(first.body, again.body);
    assert_eq!(feed(&app.token("ann"), None).await.changes.len(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn what_is_not_a_change_is_refused(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let ann = app.token("ann");
    for change in [
        json!({ "kind": "secret", "id": "a" }),
        json!({ "kind": "product", "id": "" }),
        json!({ "kind": "product", "id": "x".repeat(256) }),
        json!({ "kind": "product" }),
    ] {
        ann.post("/changes", &change).await.assert_status(422);
    }
    for cursor in ["x", "1.2", "-1", "99999999999999999999"] {
        let path = format!("/changes?since={cursor}");
        ann.get(&path).await.assert_status(400);
    }
    app.get("/changes").await.assert_status(401);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn what_the_server_changes_comes_too(db: Db) {
    let (ann, _) = users(&db).await;
    let mut tx = db.begin().await.unwrap();
    let fields = json!({ "product": "rice", "receipt": 1001 });
    CHANGES
        .record(&mut tx, ann, "bill", "b1", fields)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let app = TestApp::new::<TestApi>(db);
    let feed = feed(&app.token("ann"), None).await;
    assert_eq!(feed.changes[0].kind, "bill");
    assert_eq!(feed.changes[0].fields["receipt"], 1001);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn many_changes_come_in_pages(db: Db) {
    let (ann, _) = users(&db).await;
    let mut tx = db.begin().await.unwrap();
    for id in 0..501 {
        let id = format!("p{id:03}");
        CHANGES
            .record(&mut tx, ann, "product", &id, json!({}))
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let app = TestApp::new::<TestApi>(db);
    let first = feed(&app.token("ann"), None).await;
    assert_eq!((first.changes.len(), first.more), (500, true));
    let rest = feed(&app.token("ann"), Some(&first.cursor)).await;
    assert_eq!(ids(&rest), [("p500", false)]);
    assert!(!rest.more);
}

/// A change waits for the one before it. A device that asks in between gets neither.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_change_waits_for_the_one_before_it(db: Db) {
    let (ann, _) = users(&db).await;
    let app = TestApp::new::<TestApi>(db.clone());
    let mut slow = db.begin().await.unwrap();
    CHANGES
        .record(&mut slow, ann, "product", "slow", json!({}))
        .await
        .unwrap();

    let fast = tokio::spawn(async move {
        let mut fast = db.begin().await.unwrap();
        CHANGES
            .record(&mut fast, ann, "product", "fast", json!({}))
            .await
            .unwrap();
        fast.commit().await.unwrap();
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!fast.is_finished());
    let before = feed(&app.token("ann"), None).await;
    assert_eq!(before.changes, []);

    slow.commit().await.unwrap();
    fast.await.unwrap();
    let after = feed(&app.token("ann"), Some(&before.cursor)).await;
    assert_eq!(ids(&after), [("slow", false), ("fast", false)]);
}

/// Milliseconds since 1970.
fn now() -> i64 {
    let since = std::time::UNIX_EPOCH.elapsed().unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

/// Sends a change as Ann, with a new key, and gives the row as it is now.
async fn send(app: &TestApp, change: Value) -> Row {
    let key = Uuid::new_v4().to_string();
    let answer = app.token("ann").key(&key).post("/changes", &change).await;
    answer.assert_status(200).json()
}

fn fields(row: &Row) -> Value {
    Value::Object(row.fields.clone())
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_newest_change_of_each_field_wins(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let product = |fields: Value, at: i64| json!({ "kind": "product", "id": "rice", "fields": fields, "at": at });
    send(&app, product(json!({ "name": "Rice", "stock": 5 }), 1000)).await;

    // Ann changed the name, and Bob the stock. Both stay.
    send(&app, product(json!({ "name": "White rice" }), 2000)).await;
    let row = send(&app, product(json!({ "stock": 4 }), 1500)).await;
    assert_eq!(fields(&row), json!({ "name": "White rice", "stock": 4 }));
    assert_eq!(row.at, 2000);

    // A change that was made before, but comes later, loses.
    let row = send(
        &app,
        product(json!({ "name": "Old rice", "stock": 3 }), 1700),
    )
    .await;
    assert_eq!(fields(&row), json!({ "name": "White rice", "stock": 3 }));

    // With the same time, the one that came last wins.
    let row = send(&app, product(json!({ "name": "Brown rice" }), 2000)).await;
    assert_eq!(row.fields["name"], "Brown rice");

    let feed = feed(&app.token("ann"), None).await;
    assert_eq!(feed.changes, [row]);
    assert_eq!(feed.changes[0].at, 2000);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_time_after_the_clock_of_the_server_counts_as_its_time(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let day = 24 * 60 * 60 * 1000;
    let ahead =
        json!({ "kind": "product", "id": "rice", "fields": { "stock": 9 }, "at": now() + day });
    let row = send(&app, ahead).await;
    assert!(row.at <= now());

    // A device with the right clock changes it later, and wins.
    let later = json!({ "kind": "product", "id": "rice", "fields": { "stock": 4 }, "at": now() });
    let row = send(&app, later).await;
    assert_eq!(row.fields["stock"], 4);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_change_without_a_time_has_the_time_of_the_server(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let before = now();
    let rice = json!({ "kind": "product", "id": "rice", "fields": { "stock": 9 } });
    let row = send(&app, rice).await;
    assert!((before..=now()).contains(&row.at));

    // So it is newer than what a device did before.
    let earlier =
        json!({ "kind": "product", "id": "rice", "fields": { "stock": 1 }, "at": before - 1 });
    assert_eq!(send(&app, earlier).await.fields["stock"], 9);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_app_can_merge_a_kind_in_its_own_way(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let game =
        |fields: Value, at: i64| json!({ "kind": "game", "id": "g1", "fields": fields, "at": at });
    send(&app, game(json!({ "score": 10, "level": 1 }), 1000)).await;

    // The newer change has the lower score. The merge keeps the higher one, and the newest level.
    let row = send(&app, game(json!({ "score": 7, "level": 2 }), 2000)).await;
    assert_eq!(fields(&row), json!({ "score": 10, "level": 2 }));

    // An older change with a higher score comes late. Newest wins would drop it; the merge doesn't.
    let row = send(&app, game(json!({ "score": 12, "level": 0 }), 1500)).await;
    assert_eq!(fields(&row), json!({ "score": 12, "level": 2 }));

    // Other kinds still take the newest.
    let rice = |stock: i64, at: i64| json!({ "kind": "product", "id": "rice", "fields": { "stock": stock }, "at": at });
    send(&app, rice(10, 1000)).await;
    assert_eq!(send(&app, rice(7, 2000)).await.fields["stock"], 7);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn what_the_server_records_wins_over_what_devices_did_before(db: Db) {
    let (ann, _) = users(&db).await;
    let app = TestApp::new::<TestApi>(db.clone());
    let before = now();
    let mut tx = db.begin().await.unwrap();
    CHANGES
        .record(&mut tx, ann, "bill", "b1", json!({ "receipt": 1001 }))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let offline = json!({ "kind": "bill", "id": "b1", "fields": { "receipt": 7, "cents": 500 }, "at": before - 1 });
    let row = send(&app, offline).await;
    assert_eq!(fields(&row), json!({ "receipt": 1001, "cents": 500 }));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn each_page_goes_on_where_the_last_one_ended(db: Db) {
    let (ann, _) = users(&db).await;
    let mut tx = db.begin().await.unwrap();
    for id in 0..1200 {
        let id = format!("p{id:04}");
        CHANGES
            .record(&mut tx, ann, "product", &id, json!({ "n": 1 }))
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let app = TestApp::new::<TestApi>(db);
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = feed(&app.token("ann"), cursor.as_deref()).await;
        assert!(page.changes.len() <= 500);
        seen.extend(page.changes.iter().map(|row| row.id.clone()));
        cursor = Some(page.cursor);
        if !page.more {
            break;
        }
    }
    let all: Vec<String> = (0..1200).map(|id| format!("p{id:04}")).collect();
    assert_eq!(seen, all);

    // A change after the last page comes alone, with the cursor of the last page.
    send(
        &app,
        json!({ "kind": "product", "id": "p0003", "fields": { "n": 2 } }),
    )
    .await;
    let next = feed(&app.token("ann"), cursor.as_deref()).await;
    assert_eq!(ids(&next), [("p0003", false)]);
}

/// Changes that come at the same time wait for each other, and are all there.
#[sqlx::test(migrator = "MIGRATOR")]
async fn changes_at_the_same_time_are_all_there(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let sent = (0..20).map(|n| {
        let app = app.clone();
        tokio::spawn(async move {
            let change =
                json!({ "kind": "product", "id": format!("p{n:02}"), "fields": { "n": n } });
            send(&app, change).await
        })
    });
    for task in sent.collect::<Vec<_>>() {
        task.await.unwrap();
    }
    let feed = feed(&app.token("ann"), None).await;
    assert_eq!(feed.changes.len(), 20);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_merge_runs_for_what_the_server_records_too(db: Db) {
    let (ann, _) = users(&db).await;
    let app = TestApp::new::<TestApi>(db.clone());
    let game = json!({ "kind": "game", "id": "g1", "fields": { "score": 10, "level": 1 } });
    send(&app, game).await;
    let mut tx = db.begin().await.unwrap();
    let row = CHANGES
        .record(
            &mut tx,
            ann,
            "game",
            "g1",
            json!({ "score": 3, "level": 2 }),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(fields(&row), json!({ "score": 10, "level": 2 }));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_server_records_only_kinds_that_it_has(db: Db) {
    let (ann, _) = users(&db).await;
    let mut tx = db.begin().await.unwrap();
    let recorded = CHANGES.record(&mut tx, ann, "toy", "t1", json!({})).await;
    assert!(matches!(recorded, Err(Error::Internal(_))), "{recorded:?}");
}

/// A device that gets a row can always take it: a table there can need each field.
#[sqlx::test(migrator = "MIGRATOR")]
async fn a_row_comes_whole_also_if_one_field_changed(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let rice = |fields: Value| json!({ "kind": "product", "id": "rice", "fields": fields });
    send(&app, rice(json!({ "name": "Rice", "stock": 5 }))).await;
    let before = feed(&app.token("ann"), None).await;
    send(&app, rice(json!({ "stock": 4 }))).await;
    let after = feed(&app.token("ann"), Some(&before.cursor)).await;
    assert_eq!(
        fields(&after.changes[0]),
        json!({ "name": "Rice", "stock": 4 })
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_field_that_the_merge_leaves_out_stays(db: Db) {
    users(&db).await;
    let app = TestApp::new::<TestApi>(db);
    let tally = |fields: Value| json!({ "kind": "tally", "id": "t1", "fields": fields });
    send(&app, tally(json!({ "name": "Visits", "count": 1 }))).await;
    let row = send(&app, tally(json!({ "count": 2 }))).await;
    assert_eq!(fields(&row), json!({ "name": "Visits", "count": 2 }));
    let feed = feed(&app.token("ann"), None).await;
    assert_eq!(
        fields(&feed.changes[0]),
        json!({ "name": "Visits", "count": 2 })
    );
}
