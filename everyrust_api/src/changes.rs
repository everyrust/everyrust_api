//! Rows that apps keep on their devices and change without a connection, such as with
//! [`everyrust_sync`](https://github.com/everyrust/everyrust/tree/main/everyrust_sync).
//!
//! A device sends each change to `POST /changes`, and asks `GET /changes?since=…` for what the
//! others changed since the last time. It gets only that, with the rows that were removed.
//!
//! If two devices changed the same row, the newest change of each field wins:
//!
//! - Each change has `at`, the time on the device when the user made it, in milliseconds since
//!   1970. The server keeps the time of each field, and takes a field from a change only if the
//!   change is as new or newer. If both have the same time, the one that came last wins.
//! - A time after the clock of the server counts as the time of the server. A phone with its
//!   clock a day ahead doesn't win each conflict for a day.
//! - A removed row stays removed. Changes to it do nothing, also one that a device made after the
//!   removal. A removal has no time of its own, because nothing comes after it.
//! - An app can merge in its own way for a kind of rows, with [`Kind::merge`]. The merge runs only
//!   here, also for [`Changes::record`]. The devices take the row that it gives.
//!
//! Each row in a [`Feed`] has all of its fields, also those that didn't change, so a device can
//! always take it.
//!
//! Newest wins keeps the value, and not the step. If two devices both do `stock - 1` without a
//! connection, one step is lost. For a number that several devices count, an app keeps each step
//! as its own row and adds them up. Rows that are only added never conflict.
//!
//! ```no_run
//! use everyrust_api::changes::{Change, Changes, Feed, Kind, Since};
//! use everyrust_api::{Answer, prelude::*};
//!
//! const CHANGES: Changes = Changes::new(&[Kind::new("product"), Kind::new("bill")]);
//!
//! async fn list(State(ctx): State<Ctx>, user: Uuid, since: Since) -> Result<Json<Feed>> {
//!     Ok(Json(CHANGES.since(&ctx.db, user, &since).await?))
//! }
//!
//! async fn change(
//!     State(ctx): State<Ctx>,
//!     user: Uuid,
//!     key: IdempotencyKey,
//!     Json(change): Json<Change>,
//! ) -> Result<Json<Answer>> {
//!     let row = once!(ctx.db, key.of(user), async |tx| {
//!         CHANGES.apply(&mut *tx, user, &change).await
//!     })?;
//!     Ok(Json(row))
//! }
//! ```
//!
//! In an app, `user` is the id of the `CurrentUser`. The rows of each user are only theirs.
//! Each one has a `kind`, such as `product`, an `id`, and its fields as JSON. They are in the
//! table `synced_rows`, which new apps have.

use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    extract::{FromRequestParts, Query},
    http::request::Parts,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use sqlx::types::Json;

use crate::{
    Error, Result,
    orm::{Db, Tx},
};

/// The most rows in one answer. The client asks again for the rest.
const PAGE: usize = 500;

const LONGEST_ID: usize = 255;

/// The kinds of rows that devices can change.
#[derive(Debug, Clone, Copy)]
pub struct Changes {
    kinds: &'static [Kind],
}

/// A kind of rows, such as `product`. It is the name of the table on the device.
#[derive(Debug, Clone, Copy)]
pub struct Kind {
    name: &'static str,
    merge: Option<MergeFn>,
}

/// A merge of the app, for [`Kind::merge`].
pub type MergeFn = fn(Merge<'_>) -> Map<String, Value>;

impl Kind {
    pub const fn new(name: &'static str) -> Self {
        Self { name, merge: None }
    }

    /// Merges the changes of devices to rows of this kind with `merge`, instead of only taking the
    /// newest change of each field. It gives the fields of the row after the change. A field that
    /// it leaves out keeps the value of `newest`, so the row stays whole.
    ///
    /// ```
    /// use everyrust_api::changes::{Kind, Merge};
    /// use serde_json::{Map, Value};
    ///
    /// /// The highest score stays, whichever device sent it last.
    /// fn highest(merge: Merge) -> Map<String, Value> {
    ///     let mut fields = merge.newest;
    ///     let score = |fields: &Map<String, Value>| fields.get("score").and_then(Value::as_i64);
    ///     if let Some(best) = score(merge.stored).max(score(merge.sent)) {
    ///         fields.insert("score".to_owned(), best.into());
    ///     }
    ///     fields
    /// }
    ///
    /// const GAME: Kind = Kind::new("game").merge(highest);
    /// ```
    #[must_use]
    pub const fn merge(mut self, merge: MergeFn) -> Self {
        self.merge = Some(merge);
        self
    }
}

/// A change of a device to a row, for [`Kind::merge`].
#[derive(Debug)]
#[non_exhaustive]
pub struct Merge<'a> {
    pub id: &'a str,
    /// The fields of the row before. Empty for a new row.
    pub stored: &'a Map<String, Value>,
    /// The fields that the device changed.
    pub sent: &'a Map<String, Value>,
    /// The row after, with the newest change of each field.
    pub newest: Map<String, Value>,
}

/// What a device changed: new values of some fields, or that the row is gone.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct Change {
    pub kind: String,
    pub id: String,
    /// Each field with its new value.
    #[serde(default)]
    #[schema(value_type = Object)]
    pub fields: Map<String, Value>,
    #[serde(default)]
    pub deleted: bool,
    /// When the user made the change, in milliseconds since 1970. Without it, it is the time of
    /// the server.
    #[serde(default)]
    pub at: Option<i64>,
}

/// A row as it is now. A removed one has no fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Row {
    pub kind: String,
    pub id: String,
    #[schema(value_type = Object)]
    pub fields: Map<String, Value>,
    pub deleted: bool,
    /// The time of its newest field, in milliseconds since 1970.
    pub at: i64,
}

/// What changed since the last time.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Feed {
    /// The newest state of each row that changed, in the order of the changes.
    pub changes: Vec<Row>,
    /// For `since` the next time. The client doesn't look into it.
    pub cursor: String,
    /// There are more. Ask again with the new cursor.
    pub more: bool,
}

/// `?since=…`, the cursor of the last [`Feed`]. Without it, the client gets everything.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Since {
    since: Option<String>,
}

impl<S: Send + Sync> FromRequestParts<S> for Since {
    type Rejection = Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Error> {
        let Query(since) = Query::<Self>::from_request_parts(parts, state)
            .await
            .map_err(|_| Error::BadRequest("since is not a cursor".to_owned()))?;
        Ok(since)
    }
}

/// The version of the last change that a client has. Each user counts their own changes.
fn cursor(text: &str) -> Result<i64> {
    text.parse::<u64>()
        .ok()
        .and_then(|version| i64::try_from(version).ok())
        .ok_or_else(|| Error::BadRequest("since is not a cursor".to_owned()))
}

type Found = (String, String, Value, Json<Times>, bool, i64);

/// The time of the newest change of each field.
type Times = HashMap<String, i64>;

impl Changes {
    pub const fn new(kinds: &'static [Kind]) -> Self {
        Self { kinds }
    }

    /// What changed for this user since the cursor of the client.
    ///
    /// The changes of a user get their versions one after another, and the next one only when
    /// the last one has ended. So a client can't miss one that ends later with a smaller version.
    pub async fn since(&self, db: &Db, owner: Uuid, since: &Since) -> Result<Feed> {
        let after = since.since.as_deref().map(cursor).transpose()?.unwrap_or(0);
        let mut found: Vec<Found> = sqlx::query_as(
            "SELECT kind, id, fields, times, deleted, version FROM synced_rows
            WHERE owner = $1 AND version > $2 ORDER BY version LIMIT $3",
        )
        .bind(owner)
        .bind(after)
        .bind(i64::try_from(PAGE + 1).unwrap_or(i64::MAX))
        .fetch_all(db)
        .await?;
        let more = found.len() > PAGE;
        found.truncate(PAGE);
        let mut cursor = after;
        let mut changes = Vec::with_capacity(found.len());
        for (kind, id, fields, Json(times), deleted, version) in found {
            cursor = version;
            changes.push(Row {
                kind,
                id,
                fields: object(fields),
                deleted,
                at: newest(&times),
            });
        }
        Ok(Feed {
            changes,
            cursor: cursor.to_string(),
            more,
        })
    }

    /// Takes the change of a device, and gives the row as it is now. Use it in
    /// [`once!`](crate::once), so that a change that comes twice is done once.
    ///
    /// The newest change of each field wins, or the merge of the [`Kind`]. A removed row stays
    /// removed, and later changes to it do nothing. A change that changes nothing is new too, so
    /// that the device that sent it gets the row as it is.
    pub async fn apply(&self, tx: &mut Tx, owner: Uuid, change: &Change) -> Result<Row> {
        let Some(kind) = self.kinds.iter().find(|kind| kind.name == change.kind) else {
            return Err(Error::field(
                "kind",
                "unknown",
                "is not a kind of rows of this API",
            ));
        };
        if change.id.is_empty() || change.id.len() > LONGEST_ID {
            return Err(Error::field("id", "length", "needs 1 to 255 characters"));
        }
        if change.deleted {
            delete(tx, owner, &change.kind, &change.id).await
        } else {
            let now = now();
            // A device with its clock ahead would otherwise win each conflict until then.
            let at = change.at.map_or(now, |at| at.min(now));
            let (mut row, mut times, version) = load(tx, owner, &change.kind, &change.id).await?;
            take(&mut row, &mut times, &change.fields, at, kind.merge);
            save(tx, owner, row, &times, version).await
        }
    }

    /// Changes these fields of a row, or makes it, in a handler of the app itself. The devices of
    /// the user get it with the next [`Changes::since`]. `fields` is a JSON object.
    ///
    /// It has the time of the server, so it wins over the changes that devices made before. The
    /// merge of the [`Kind`] runs too, as for a change of a device.
    ///
    /// ```no_run
    /// # use everyrust_api::{changes::{Changes, Kind}, prelude::*};
    /// # const CHANGES: Changes = Changes::new(&[Kind::new("bill")]);
    /// # async fn example(tx: &mut Tx, user_id: Uuid) -> Result<()> {
    /// CHANGES.record(tx, user_id, "bill", "b1", serde_json::json!({ "receipt": 1001 })).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// A `kind` that is not one of these is a mistake of the app, and an internal error.
    pub async fn record(
        &self,
        tx: &mut Tx,
        owner: Uuid,
        kind: &str,
        id: &str,
        fields: Value,
    ) -> Result<Row> {
        let Some(found) = self.kinds.iter().find(|found| found.name == kind) else {
            return Err(anyhow::anyhow!("{kind} is not a kind of rows of this API").into());
        };
        let (mut row, mut times, version) = load(tx, owner, kind, id).await?;
        take(&mut row, &mut times, &object(fields), now(), found.merge);
        save(tx, owner, row, &times, version).await
    }
}

/// Removes a row. Its id stays taken, and later changes to it do nothing.
pub async fn delete(tx: &mut Tx, owner: Uuid, kind: &str, id: &str) -> Result<Row> {
    let (mut row, times, version) = load(tx, owner, kind, id).await?;
    row.fields.clear();
    row.deleted = true;
    save(tx, owner, row, &times, version).await
}

/// Takes from `sent` each field that is as new as the one in the row, or newer.
fn take(
    row: &mut Row,
    times: &mut Times,
    sent: &Map<String, Value>,
    at: i64,
    merge: Option<MergeFn>,
) {
    if row.deleted {
        return;
    }
    let mut newest = row.fields.clone();
    for (name, value) in sent {
        // The later one wins if both have the same time.
        if times.get(name).is_none_or(|time| *time <= at) {
            newest.insert(name.clone(), value.clone());
        }
    }
    let fields = match merge {
        Some(merge) => {
            // A field that the merge leaves out keeps its newest value. The row stays whole, so
            // that a device can always take it.
            let mut fields = newest.clone();
            fields.extend(merge(Merge {
                id: &row.id,
                stored: &row.fields,
                sent,
                newest,
            }));
            fields
        }
        None => newest,
    };
    for name in sent.keys() {
        let time = times.entry(name.clone()).or_insert(at);
        *time = (*time).max(at);
    }
    row.fields = fields;
    row.at = self::newest(times);
}

/// The row with the time of each field, or an empty one, and the version of this change.
///
/// The version comes first: the other changes of the user wait for it until the end of `tx`.
/// Then they get larger versions, and end later. The row can't change in the meantime either.
async fn load(tx: &mut Tx, owner: Uuid, kind: &str, id: &str) -> Result<(Row, Times, i64)> {
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO synced_versions (owner, version) VALUES ($1, 1)
        ON CONFLICT (owner) DO UPDATE SET version = synced_versions.version + 1
        RETURNING version",
    )
    .bind(owner)
    .fetch_one(&mut *tx)
    .await?;
    let found: Option<(Value, Json<Times>, bool)> = sqlx::query_as(
        "SELECT fields, times, deleted FROM synced_rows
        WHERE owner = $1 AND kind = $2 AND id = $3 FOR UPDATE",
    )
    .bind(owner)
    .bind(kind)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (fields, Json(times), deleted) = found.unwrap_or_default();
    let row = Row {
        kind: kind.to_owned(),
        id: id.to_owned(),
        fields: object(fields),
        deleted,
        at: newest(&times),
    };
    Ok((row, times, version))
}

async fn save(tx: &mut Tx, owner: Uuid, row: Row, times: &Times, version: i64) -> Result<Row> {
    sqlx::query(
        "INSERT INTO synced_rows (owner, kind, id, fields, times, deleted, version)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        ON CONFLICT (owner, kind, id) DO UPDATE SET fields = excluded.fields,
            times = excluded.times, deleted = excluded.deleted, version = excluded.version",
    )
    .bind(owner)
    .bind(&row.kind)
    .bind(&row.id)
    .bind(Value::Object(row.fields.clone()))
    .bind(Json(times))
    .bind(row.deleted)
    .bind(version)
    .execute(tx)
    .await?;
    Ok(row)
}

/// The time of the newest field, or 0.
fn newest(times: &Times) -> i64 {
    times.values().max().copied().unwrap_or_default()
}

/// Milliseconds since 1970, on the clock of this server.
fn now() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(fields) => fields,
        _ => Map::new(),
    }
}
