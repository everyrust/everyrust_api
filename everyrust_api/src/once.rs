use axum::{
    extract::{FromRequestParts, OriginalUri},
    http::{HeaderName, StatusCode, request::Parts},
};
use serde::{Serialize, Serializer};
use serde_json::value::RawValue;
use utoipa::{
    IntoParams, PartialSchema,
    openapi::{
        Required,
        path::{Parameter, ParameterBuilder, ParameterIn},
    },
};
use uuid::Uuid;

use crate::{
    Error, Result,
    orm::{Db, Tx},
};

pub(crate) const HEADER: HeaderName = HeaderName::from_static("idempotency-key");

const LONGEST: usize = 255;

/// The `Idempotency-Key` of a request, with which a client can send it again without doing it
/// twice. For [`once!`](crate::once).
///
/// A client that gets no answer can't know if the server did the work. So it sends the same
/// request with the same key again. An app that works offline does this all the time. The key is
/// a random text of the client. Requests without one are fine too.
#[derive(Debug, Clone)]
pub struct IdempotencyKey(Option<Request>);

#[derive(Debug, Clone)]
struct Request {
    key: String,
    /// Such as `POST /posts`.
    endpoint: String,
}

impl IdempotencyKey {
    /// The key is from this user. Another user with the same key doesn't get the answer.
    pub fn of(self, user: Uuid) -> Once {
        Once {
            user: Some(user),
            request: self.0,
        }
    }

    /// For paths without an account. **Everyone who knows the key can get the answer.**
    pub fn of_anyone(self) -> Once {
        Once {
            user: None,
            request: self.0,
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for IdempotencyKey {
    type Rejection = Error;

    #[allow(clippy::unused_async_trait_impl)]
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Error> {
        let Some(key) = parts.headers.get(HEADER) else {
            return Ok(Self(None));
        };
        let key = key
            .to_str()
            .ok()
            .filter(|key| !key.is_empty() && key.len() <= LONGEST)
            .ok_or_else(|| {
                Error::BadRequest(format!("Idempotency-Key needs 1 to {LONGEST} characters"))
            })?;
        let uri = parts.extensions.get::<OriginalUri>();
        let path = uri.map_or_else(|| parts.uri.path(), |uri| uri.path());
        Ok(Self(Some(Request {
            key: key.to_owned(),
            endpoint: format!("{} {path}", parts.method),
        })))
    }
}

impl IntoParams for IdempotencyKey {
    fn into_params(_: impl Fn() -> Option<ParameterIn>) -> Vec<Parameter> {
        vec![
            ParameterBuilder::new()
                .name("Idempotency-Key")
                .parameter_in(ParameterIn::Header)
                .required(Required::False)
                .description(Some(
                    "A random text. The same request with the same key is done only once.",
                ))
                .schema(Some(String::schema()))
                .build(),
        ]
    }
}

/// Whose request it is, for [`once!`](crate::once).
#[derive(Debug, Clone)]
pub struct Once {
    user: Option<Uuid>,
    request: Option<Request>,
}

/// What [`once!`](crate::once) gives. As JSON, it is the same each time.
#[derive(Debug, Clone)]
pub struct Answer {
    json: Box<RawValue>,
    is_new: bool,
}

impl Answer {
    /// Whether the work was done now, and not earlier. Send mails only then.
    pub const fn is_new(&self) -> bool {
        self.is_new
    }
}

impl Serialize for Answer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.json.serialize(serializer)
    }
}

/// A [`transaction!`](crate::transaction) that is done only once for each
/// [`IdempotencyKey`]. If the key was there before, it gives the first answer again.
///
/// ```no_run
/// # use everyrust_api::{once, prelude::*};
/// # #[derive(serde::Serialize, Model)]
/// # struct Post { id: Uuid, title: String }
/// # async fn example(ctx: Ctx, user_id: Uuid, key: IdempotencyKey) -> Result<()> {
/// let post = once!(ctx.db, key.of(user_id), async |tx| {
///     Post::create(&mut *tx, Post::TITLE.set("Hi")).await
/// })?;
/// # Ok(())
/// # }
/// ```
///
/// The result is an [`Answer`](crate::Answer), for `Json(post)`. If the work fails, nothing is
/// remembered, so the client can try again with the same key. Without a key, it is a normal
/// transaction.
///
/// It needs the table `idempotency_keys`, which new apps have.
#[macro_export]
macro_rules! once {
    ($db:expr, $once:expr, async |$tx:ident| $work:expr) => {
        $crate::orm::typed(async {
            let once: $crate::Once = $once;
            let answer = $crate::transaction!($db, async |tx| {
                let claim = match once.claim(&mut *tx).await? {
                    ::std::result::Result::Ok(claim) => claim,
                    ::std::result::Result::Err(answer) => {
                        return ::std::result::Result::Ok(answer);
                    }
                };
                let result = {
                    let $tx: &mut $crate::orm::Tx = &mut *tx;
                    $crate::orm::typed(async { $work }).await?
                };
                claim.keep(&mut *tx, &result).await
            })?;
            once.tidy_up(&$db).await;
            ::std::result::Result::Ok(answer)
        })
        .await
    };
}

/// The row of a key that is not done yet, or `None` without a key.
#[doc(hidden)]
#[derive(Debug)]
pub struct Claim(Option<String>);

impl Once {
    /// Makes the row of the key. If the same request is busy elsewhere, this waits for it.
    /// Gives the first answer if there is one.
    ///
    /// It doesn't look for the row before. In a serializable transaction, that would be a
    /// conflict with everyone who makes a row at the same time.
    #[doc(hidden)]
    pub async fn claim(&self, tx: &mut Tx) -> Result<Result<Claim, Answer>> {
        let Some(Request { key, endpoint }) = &self.request else {
            return Ok(Ok(Claim(None)));
        };
        let row: Option<String> = sqlx::query_scalar(
            "INSERT INTO idempotency_keys (user_id, key, endpoint) VALUES ($1, $2, $3)
            ON CONFLICT DO NOTHING RETURNING ctid::text",
        )
        .bind(self.user)
        .bind(key)
        .bind(endpoint)
        .fetch_optional(&mut *tx)
        .await?;
        if row.is_some() {
            return Ok(Ok(Claim(row)));
        }
        let (first, answer): (String, String) = sqlx::query_as(
            "SELECT endpoint, answer FROM idempotency_keys
            WHERE user_id IS NOT DISTINCT FROM $1 AND key = $2",
        )
        .bind(self.user)
        .bind(key)
        .fetch_one(tx)
        .await?;
        if first != *endpoint {
            return Err(Error::Status(
                StatusCode::UNPROCESSABLE_ENTITY,
                "this Idempotency-Key was used for another request".to_owned(),
            ));
        }
        let json = RawValue::from_string(answer).map_err(anyhow::Error::from)?;
        Ok(Err(Answer {
            json,
            is_new: false,
        }))
    }

    /// Sometimes removes the old keys of everyone. A client doesn't try that long.
    #[doc(hidden)]
    pub async fn tidy_up(&self, db: &Db) {
        let one_in_64 = Uuid::now_v7().as_bytes()[15].is_multiple_of(64);
        if self.request.is_none() || !one_in_64 {
            return;
        }
        if let Err(error) = forget_old(db).await {
            tracing::error!(%error, "could not remove the old idempotency keys");
        }
    }
}

async fn forget_old(db: &Db) -> Result<()> {
    sqlx::query("DELETE FROM idempotency_keys WHERE created_at < now() - interval '90 days'")
        .execute(db)
        .await?;
    Ok(())
}

impl Claim {
    #[doc(hidden)]
    pub async fn keep(self, tx: &mut Tx, result: &impl Serialize) -> Result<Answer> {
        let json = serde_json::value::to_raw_value(result).map_err(anyhow::Error::from)?;
        if let Self(Some(row)) = self {
            // Nobody else can see or move the row before the end of the transaction. With its
            // place, Postgres doesn't read other rows, which would be a conflict too.
            sqlx::query("UPDATE idempotency_keys SET answer = $1 WHERE ctid = $2::tid")
                .bind(json.get())
                .bind(row)
                .execute(tx)
                .await?;
        }
        Ok(Answer { json, is_new: true })
    }
}
