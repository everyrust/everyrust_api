//! Models: rows of a table as Rust structs.
//!
//! ```no_run
//! use everyrust_api::prelude::*;
//!
//! #[derive(Debug, Model)]
//! #[has_many(posts: Post)]
//! pub struct User {
//!     pub id: Uuid,
//!     pub name: String,
//! }
//!
//! #[derive(Debug, Model)]
//! pub struct Post {
//!     pub id: Uuid,
//!     #[belongs_to(User)]
//!     pub user_id: Uuid,
//!     pub title: String,
//!     pub subtitle: Option<String>,
//!     pub likes: i32,
//! }
//!
//! # async fn example(db: &Db, user: User) -> Result<()> {
//! let post = Post::create(db, (Post::USER_ID.set(user.id), Post::TITLE.set("Hi"), Post::LIKES.set(0))).await?;
//! let post = post.update(db, Post::TITLE.set("Hello")).await?;
//!
//! let popular = Post::query()
//!     .filter(Post::LIKES.gt(10).or(Post::TITLE.starts_with("Hello")))
//!     .order_by(Post::LIKES.desc())
//!     .limit(5)
//!     .all(db)
//!     .await?;
//!
//! let author = post.user(db).await?;
//! let theirs = author.posts().count(db).await?;
//! post.delete(db).await?;
//! # Ok(())
//! # }
//! ```
//!
//! By convention the table of `BlogPost` is `blog_posts`, the primary key is `id: Uuid`, and
//! `updated_at` changes by itself. The database sets `created_at`.
//!
//! Every function takes the pool, or `&mut *tx` in a
//! [`transaction!`](crate::transaction). For anything that is not
//! here, write SQL: `sqlx::query_as::<_, Post>("SELECT …")` works with every model.

use std::{collections::HashMap, fmt, marker::PhantomData, ops::Not, sync::Arc, time::Duration};

use axum::http::StatusCode;
use sqlx::{
    Encode, FromRow, PgConnection, PgPool, Postgres, QueryBuilder, Transaction, Type,
    postgres::{PgExecutor, PgHasArrayType, PgRow},
};
use uuid::Uuid;

use crate::{
    Error, Result,
    page::{Page, Paged},
};

/// The connections to the database.
pub type Db = PgPool;

/// The connection of a transaction. Pass it on as `&mut *tx`.
pub type Tx = PgConnection;

const ATTEMPTS: u32 = 10;

/// Does all of the work, or nothing of it. An error, a panic or a client that goes away undoes
/// everything.
///
/// ```no_run
/// # use everyrust_api::prelude::*;
/// # #[derive(Model)]
/// # struct Account { id: Uuid, cents: i64 }
/// # async fn example(ctx: Ctx, from: Uuid, to: Uuid, cents: i64) -> Result<()> {
/// transaction!(ctx.db, async |tx| {
///     let from = Account::find(&mut *tx, from).await?;
///     let to = Account::find(&mut *tx, to).await?;
///     if from.cents < cents {
///         return Err(Error::Conflict("there is not enough money".to_owned()));
///     }
///     from.update(&mut *tx, Account::CENTS.set(from.cents - cents)).await?;
///     to.update(&mut *tx, Account::CENTS.set(to.cents + cents)).await?;
///     Ok(())
/// })
/// # }
/// ```
///
/// This is a [`Result`]. A `return` or a `?` inside only ends the transaction.
///
/// The result is as if transactions ran one after another (`SERIALIZABLE`). If two are in
/// conflict, one of them **runs again**. So only use `tx` in it, and send mails or call other
/// services after it.
///
/// One `create`, `update` or `delete` is a transaction already, and doesn't need this.
// This is not a function with a closure, because the compiler can't see yet that the future of
// an async closure is `Send`, and a handler needs that.
#[macro_export]
macro_rules! transaction {
    ($db:expr, async |$tx:ident| $work:expr) => {
        $crate::orm::typed(async {
            let db: &$crate::orm::Db = &$db;
            let mut attempt = 1;
            loop {
                let mut transaction = $crate::orm::begin(db).await?;
                let result = {
                    let $tx: &mut $crate::orm::Tx = &mut transaction;
                    $crate::orm::typed(async { $work }).await
                };
                match $crate::orm::finish(transaction, result, attempt).await {
                    Some(result) => break result,
                    None => attempt += 1,
                }
            }
        })
        .await
    };
}

/// Tells the compiler which error `?` makes.
#[doc(hidden)]
pub fn typed<T, F: Future<Output = Result<T>>>(work: F) -> F {
    work
}

#[doc(hidden)]
pub async fn begin(db: &Db) -> Result<Transaction<'static, Postgres>> {
    Ok(db.begin_with("BEGIN ISOLATION LEVEL SERIALIZABLE").await?)
}

/// Ends a transaction. Without a result, it has to run again.
#[doc(hidden)]
pub async fn finish<T>(
    tx: Transaction<'static, Postgres>,
    result: Result<T>,
    attempt: u32,
) -> Option<Result<T>> {
    let result = match result {
        Ok(value) => tx.commit().await.map(|()| value).map_err(Error::from),
        Err(error) => {
            // The first error says more than one of the rollback.
            tx.rollback().await.ok();
            Err(error)
        }
    };
    match result {
        Err(error) if is_conflict(&error) => {
            if attempt >= ATTEMPTS {
                tracing::error!(%error, "a transaction was in conflict with others too often");
                return Some(Err(Error::Status(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "try again in a moment".to_owned(),
                )));
            }
            // The last byte is random, so that those in conflict don't meet again.
            let random = u64::from(Uuid::now_v7().as_bytes()[15]);
            tokio::time::sleep(Duration::from_millis(random * u64::from(attempt) / 32)).await;
            None
        }
        result => Some(result),
    }
}

/// Postgres stopped a transaction because of another one, and asks to try it again.
fn is_conflict(error: &Error) -> bool {
    let Error::Internal(error) = error else {
        return false;
    };
    let Some(sqlx::Error::Database(error)) = error.downcast_ref() else {
        return false;
    };
    // serialization_failure and deadlock_detected
    matches!(error.code().as_deref(), Some("40001" | "40P01"))
}

/// `&Db`, or `&mut *tx` in a transaction.
pub trait Executor<'e>: PgExecutor<'e> {}
impl<'e, T: PgExecutor<'e>> Executor<'e> for T {}

/// What a column can hold.
pub trait Value:
    for<'q> Encode<'q, Postgres> + Type<Postgres> + Clone + Send + Sync + 'static
{
}
impl<T> Value for T where
    T: for<'q> Encode<'q, Postgres> + Type<Postgres> + Clone + Send + Sync + 'static
{
}

type Builder = QueryBuilder<Postgres>;

/// Adds a value to a statement, as a parameter and never as text.
#[derive(Clone)]
struct Bind(Arc<dyn Fn(&mut Builder) + Send + Sync>);

impl Bind {
    fn new(value: impl Value) -> Self {
        Self(Arc::new(move |sql| {
            sql.push_bind(value.clone());
        }))
    }
}

/// Marks a column that is `NOT NULL`.
#[derive(Debug, Clone, Copy)]
pub struct Required;
/// Marks a column that can be `NULL`.
#[derive(Debug, Clone, Copy)]
pub struct Optional;

/// A column of the model `M` with values of the type `T`, such as `Post::TITLE`.
pub struct Column<M, T, N = Required> {
    name: &'static str,
    #[allow(clippy::type_complexity)]
    kind: PhantomData<fn() -> (M, T, N)>,
}

impl<M, T, N> Clone for Column<M, T, N> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<M, T, N> Copy for Column<M, T, N> {}

impl<M, T, N> Column<M, T, N> {
    #[doc(hidden)]
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            kind: PhantomData,
        }
    }

    pub const fn name(self) -> &'static str {
        self.name
    }

    /// Smallest first.
    pub fn asc(self) -> Order<M> {
        Order {
            column: self.name,
            descending: false,
            model: PhantomData,
        }
    }

    /// Largest first.
    pub fn desc(self) -> Order<M> {
        Order {
            descending: true,
            ..self.asc()
        }
    }
}

impl<M, T: Value, N> Column<M, T, N> {
    fn compare(self, operator: &'static str, value: T) -> Filter<M> {
        Filter::new(Condition::Compare(self.name, operator, Bind::new(value)))
    }

    pub fn eq(self, value: impl Into<T>) -> Filter<M> {
        self.compare(" = ", value.into())
    }

    /// Like in SQL, this leaves out rows where the column is `NULL`.
    pub fn ne(self, value: impl Into<T>) -> Filter<M> {
        self.compare(" <> ", value.into())
    }

    pub fn gt(self, value: impl Into<T>) -> Filter<M> {
        self.compare(" > ", value.into())
    }

    pub fn gte(self, value: impl Into<T>) -> Filter<M> {
        self.compare(" >= ", value.into())
    }

    pub fn lt(self, value: impl Into<T>) -> Filter<M> {
        self.compare(" < ", value.into())
    }

    pub fn lte(self, value: impl Into<T>) -> Filter<M> {
        self.compare(" <= ", value.into())
    }

    /// One of the values. Without values, nothing matches.
    pub fn is_in(self, values: impl IntoIterator<Item = impl Into<T>>) -> Filter<M>
    where
        T: PgHasArrayType,
    {
        let values: Vec<T> = values.into_iter().map(Into::into).collect();
        Filter::new(Condition::Any(self.name, Bind::new(values)))
    }
}

impl<M, N> Column<M, String, N> {
    /// Contains the text, in upper or lower case.
    pub fn contains(self, text: &str) -> Filter<M> {
        self.like(format!("%{}%", escape_like(text)))
    }

    /// Starts with the text, in upper or lower case.
    pub fn starts_with(self, text: &str) -> Filter<M> {
        self.like(format!("{}%", escape_like(text)))
    }

    fn like(self, pattern: String) -> Filter<M> {
        Filter::new(Condition::Compare(self.name, " ILIKE ", Bind::new(pattern)))
    }
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

impl<M, T: Value> Column<M, T, Required> {
    pub fn set(self, value: impl Into<T>) -> Set<M> {
        Set::new(self.name, Bind::new(value.into()))
    }
}

impl<M, T: Value> Column<M, T, Optional>
where
    Option<T>: Value,
{
    /// Takes a value, or `None` for `NULL`.
    pub fn set(self, value: impl Into<Option<T>>) -> Set<M> {
        Set::new(self.name, Bind::new(value.into()))
    }

    pub fn is_null(self) -> Filter<M> {
        Filter::new(Condition::Null(self.name))
    }

    pub fn is_not_null(self) -> Filter<M> {
        !self.is_null()
    }
}

#[derive(Clone)]
enum Condition {
    Compare(&'static str, &'static str, Bind),
    Any(&'static str, Bind),
    Null(&'static str),
    Both(Box<Condition>, Box<Condition>),
    Either(Box<Condition>, Box<Condition>),
    Not(Box<Condition>),
}

impl Condition {
    fn write(&self, sql: &mut Builder) {
        match self {
            Self::Compare(column, operator, value) => {
                name(sql, column);
                sql.push(operator);
                (value.0)(sql);
            }
            Self::Any(column, values) => {
                name(sql, column);
                sql.push(" = ANY(");
                (values.0)(sql);
                sql.push(")");
            }
            Self::Null(column) => {
                name(sql, column);
                sql.push(" IS NULL");
            }
            Self::Both(a, b) => Self::pair(sql, a, " AND ", b),
            Self::Either(a, b) => Self::pair(sql, a, " OR ", b),
            Self::Not(condition) => {
                sql.push("NOT (");
                condition.write(sql);
                sql.push(")");
            }
        }
    }

    fn pair(sql: &mut Builder, a: &Self, word: &str, b: &Self) {
        sql.push("(");
        a.write(sql);
        sql.push(word);
        b.write(sql);
        sql.push(")");
    }
}

/// Which rows of `M`. Made by a [`Column`], and joined with [`and`](Self::and),
/// [`or`](Self::or) and `!`.
pub struct Filter<M> {
    condition: Condition,
    model: PhantomData<fn() -> M>,
}

impl<M> Filter<M> {
    const fn new(condition: Condition) -> Self {
        Self {
            condition,
            model: PhantomData,
        }
    }

    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self::new(Condition::Both(
            Box::new(self.condition),
            Box::new(other.condition),
        ))
    }

    #[must_use]
    pub fn or(self, other: Self) -> Self {
        Self::new(Condition::Either(
            Box::new(self.condition),
            Box::new(other.condition),
        ))
    }
}

impl<M> Clone for Filter<M> {
    fn clone(&self) -> Self {
        Self::new(self.condition.clone())
    }
}

impl<M> Not for Filter<M> {
    type Output = Self;

    fn not(self) -> Self {
        Self::new(Condition::Not(Box::new(self.condition)))
    }
}

/// How to sort. Made by [`Column::asc`] and [`Column::desc`].
pub struct Order<M> {
    column: &'static str,
    descending: bool,
    model: PhantomData<fn() -> M>,
}

/// A new value for a column. Made by `Post::TITLE.set("Hi")`.
pub struct Set<M> {
    column: &'static str,
    value: Bind,
    model: PhantomData<fn() -> M>,
}

impl<M> Set<M> {
    const fn new(column: &'static str, value: Bind) -> Self {
        Self {
            column,
            value,
            model: PhantomData,
        }
    }
}

/// What `create` and `update` take: one [`Set`], a struct with `#[derive(Changes)]`, or a
/// tuple of those. If a column is there twice, the last one counts.
pub trait Changes<M> {
    #[doc(hidden)]
    fn add_to(self, sets: &mut Vec<Set<M>>);
}

impl<M> Changes<M> for Set<M> {
    fn add_to(self, sets: &mut Vec<Self>) {
        sets.push(self);
    }
}

impl<M> Changes<M> for Vec<Set<M>> {
    fn add_to(mut self, sets: &mut Self) {
        sets.append(&mut self);
    }
}

macro_rules! tuples {
    ($($name:ident)+) => {
        impl<M, $($name: Changes<M>),+> Changes<M> for ($($name,)+) {
            #[allow(non_snake_case)]
            fn add_to(self, sets: &mut Vec<Set<M>>) {
                let ($($name,)+) = self;
                $($name.add_to(sets);)+
            }
        }
    };
}
tuples!(A);
tuples!(A B);
tuples!(A B C);
tuples!(A B C D);
tuples!(A B C D E);
tuples!(A B C D E F);
tuples!(A B C D E F G);
tuples!(A B C D E F G H);

fn collect<M>(changes: impl Changes<M>) -> Vec<Set<M>> {
    let mut all = Vec::new();
    changes.add_to(&mut all);
    let mut sets: Vec<Set<M>> = Vec::with_capacity(all.len());
    for set in all {
        match sets.iter_mut().find(|s| s.column == set.column) {
            Some(earlier) => *earlier = set,
            None => sets.push(set),
        }
    }
    sets
}

fn name(sql: &mut Builder, name: &str) {
    sql.push('"').push(name).push('"');
}

fn names<'a>(sql: &mut Builder, all: impl IntoIterator<Item = &'a str>) {
    for (i, column) in all.into_iter().enumerate() {
        if i > 0 {
            sql.push(", ");
        }
        name(sql, column);
    }
}

/// A row of a table. Use `#[derive(Model)]`.
#[allow(async_fn_in_trait)]
pub trait Model: for<'r> FromRow<'r, PgRow> + Send + Unpin + Sized + 'static {
    const TABLE: &'static str;
    const COLUMNS: &'static [&'static str];
    #[doc(hidden)]
    const HAS_UPDATED_AT: bool;

    fn id(&self) -> Uuid;

    /// Starts a query for all rows.
    fn query() -> Query<Self> {
        Query::default()
    }

    /// The row with this id, or [`Error::NotFound`].
    fn find<'e>(db: impl Executor<'e>, id: Uuid) -> impl Future<Output = Result<Self>> + Send {
        Self::query().find(db, id)
    }

    /// The rows with these ids, by id. Use it to get what many rows belong to with one
    /// statement, instead of one for each row.
    fn find_many<'e>(
        db: impl Executor<'e>,
        ids: impl IntoIterator<Item = Uuid>,
    ) -> impl Future<Output = Result<HashMap<Uuid, Self>>> + Send {
        let ids: Vec<Uuid> = ids.into_iter().collect();
        let rows = Self::query()
            .filter(Column::<Self, Uuid>::new("id").is_in(ids))
            .all(db);
        async move { Ok(rows.await?.into_iter().map(|m| (m.id(), m)).collect()) }
    }

    /// Adds a row. It gets a new id, unless the changes have one.
    fn create<'e>(
        db: impl Executor<'e>,
        changes: impl Changes<Self>,
    ) -> impl Future<Output = Result<Self>> + Send {
        let mut sets = collect(changes);
        if !sets.iter().any(|s| s.column == "id") {
            sets.push(Column::<Self, Uuid>::new("id").set(Uuid::now_v7()));
        }
        let mut sql = Builder::new("INSERT INTO ");
        name(&mut sql, Self::TABLE);
        sql.push(" (");
        names(&mut sql, sets.iter().map(|s| s.column));
        sql.push(") VALUES (");
        for (i, set) in sets.iter().enumerate() {
            if i > 0 {
                sql.push(", ");
            }
            (set.value.0)(&mut sql);
        }
        sql.push(") RETURNING ");
        names(&mut sql, Self::COLUMNS.iter().copied());
        async move { Ok(sql.build_query_as().fetch_one(db).await?) }
    }

    /// Changes this row, and returns it as it is now in the database.
    fn update<'e>(
        &self,
        db: impl Executor<'e>,
        changes: impl Changes<Self>,
    ) -> impl Future<Output = Result<Self>> + Send {
        let sets = collect(changes);
        let mut sql = Builder::new("UPDATE ");
        name(&mut sql, Self::TABLE);
        sql.push(" SET ");
        write_sets::<Self>(&mut sql, &sets);
        sql.push(" WHERE \"id\" = ").push_bind(self.id());
        sql.push(" RETURNING ");
        names(&mut sql, Self::COLUMNS.iter().copied());
        async move { Ok(sql.build_query_as().fetch_one(db).await?) }
    }

    /// Removes this row. If it is gone already, this is [`Error::NotFound`].
    fn delete<'e>(self, db: impl Executor<'e>) -> impl Future<Output = Result<()>> + Send {
        let id = self.id();
        async move {
            let gone = Self::query()
                .filter(Column::<Self, Uuid>::new("id").eq(id))
                .delete_all(db)
                .await?;
            if gone == 0 {
                Err(Error::NotFound)
            } else {
                Ok(())
            }
        }
    }
}

fn write_sets<M: Model>(sql: &mut Builder, sets: &[Set<M>]) {
    for (i, set) in sets.iter().enumerate() {
        if i > 0 {
            sql.push(", ");
        }
        name(sql, set.column);
        sql.push(" = ");
        (set.value.0)(sql);
    }
    if sets.is_empty() {
        // An update needs at least one column.
        sql.push("\"id\" = \"id\"");
    }
    if M::HAS_UPDATED_AT && !sets.iter().any(|s| s.column == "updated_at") {
        sql.push(", \"updated_at\" = now()");
    }
}

/// Rows of `M`, before they are read. Nothing happens until a function that takes the
/// database.
pub struct Query<M> {
    filters: Vec<Filter<M>>,
    orders: Vec<Order<M>>,
    limit: Option<i64>,
    offset: Option<i64>,
}

impl<M> Default for Query<M> {
    fn default() -> Self {
        Self {
            filters: Vec::new(),
            orders: Vec::new(),
            limit: None,
            offset: None,
        }
    }
}

impl<M> fmt::Debug for Query<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Query").finish_non_exhaustive()
    }
}

impl<M: Model> Query<M> {
    /// Only rows that match. With more than one, all have to match.
    #[must_use]
    pub fn filter(mut self, filter: Filter<M>) -> Self {
        self.filters.push(filter);
        self
    }

    /// Sorts. A second one sorts what is equal in the first.
    #[must_use]
    pub fn order_by(mut self, order: Order<M>) -> Self {
        self.orders.push(order);
        self
    }

    #[must_use]
    pub const fn limit(mut self, rows: u32) -> Self {
        self.limit = Some(rows as i64);
        self
    }

    #[must_use]
    pub const fn offset(mut self, rows: u32) -> Self {
        self.offset = Some(rows as i64);
        self
    }

    fn write_filters(&self, sql: &mut Builder) {
        for (i, filter) in self.filters.iter().enumerate() {
            sql.push(if i == 0 { " WHERE " } else { " AND " });
            filter.condition.write(sql);
        }
    }

    fn select(&self) -> Builder {
        let mut sql = Builder::new("SELECT ");
        names(&mut sql, M::COLUMNS.iter().copied());
        sql.push(" FROM ");
        name(&mut sql, M::TABLE);
        self.write_filters(&mut sql);
        sql.push(" ORDER BY ");
        for order in &self.orders {
            name(&mut sql, order.column);
            sql.push(if order.descending { " DESC, " } else { ", " });
        }
        // Without this, rows that are equal could be on two pages, or on none.
        sql.push(if self.orders.first().is_some_and(|o| o.descending) {
            "\"id\" DESC"
        } else {
            "\"id\""
        });
        if let Some(limit) = self.limit {
            sql.push(" LIMIT ").push_bind(limit);
        }
        if let Some(offset) = self.offset {
            sql.push(" OFFSET ").push_bind(offset);
        }
        sql
    }

    /// The SQL of this query, to look at.
    pub fn to_sql(&self) -> String {
        self.select().sql().as_str().to_owned()
    }

    /// All rows. Think of [`limit`](Self::limit) or [`page`](Self::page) if there can be many.
    pub async fn all<'e>(self, db: impl Executor<'e>) -> Result<Vec<M>> {
        Ok(self.select().build_query_as().fetch_all(db).await?)
    }

    /// The first row, if there is one.
    pub async fn first<'e>(self, db: impl Executor<'e>) -> Result<Option<M>> {
        let mut sql = self.limit(1).select();
        Ok(sql.build_query_as().fetch_optional(db).await?)
    }

    /// The first row, or [`Error::NotFound`].
    pub async fn one<'e>(self, db: impl Executor<'e>) -> Result<M> {
        self.first(db).await?.ok_or(Error::NotFound)
    }

    /// The row with this id if the query has it, or [`Error::NotFound`].
    ///
    /// `user.posts().find(db, id)` can't find the post of someone else.
    pub async fn find<'e>(self, db: impl Executor<'e>, id: Uuid) -> Result<M> {
        self.filter(Column::<M, Uuid>::new("id").eq(id))
            .one(db)
            .await
    }

    /// How many rows match. The limit and the offset don't matter.
    pub async fn count<'e>(&self, db: impl Executor<'e>) -> Result<i64> {
        let mut sql = Builder::new("SELECT count(*) FROM ");
        name(&mut sql, M::TABLE);
        self.write_filters(&mut sql);
        Ok(sql.build_query_scalar().fetch_one(db).await?)
    }

    pub async fn exists<'e>(&self, db: impl Executor<'e>) -> Result<bool> {
        let mut sql = Builder::new("SELECT EXISTS (SELECT 1 FROM ");
        name(&mut sql, M::TABLE);
        self.write_filters(&mut sql);
        sql.push(")");
        Ok(sql.build_query_scalar().fetch_one(db).await?)
    }

    /// One page of the rows, and how many there are.
    pub async fn page(self, db: &Db, page: Page) -> Result<Paged<M>> {
        let total = self.count(db).await?;
        let data = self
            .limit(page.per_page())
            .offset(page.offset())
            .all(db)
            .await?;
        Ok(Paged::new(data, page, total))
    }

    /// Changes all rows that match, and returns how many. The limit doesn't matter.
    pub async fn update_all<'e>(
        self,
        db: impl Executor<'e>,
        changes: impl Changes<M>,
    ) -> Result<u64> {
        let mut sql = Builder::new("UPDATE ");
        name(&mut sql, M::TABLE);
        sql.push(" SET ");
        write_sets::<M>(&mut sql, &collect(changes));
        self.write_filters(&mut sql);
        Ok(sql.build().execute(db).await?.rows_affected())
    }

    /// Removes all rows that match, and returns how many. The limit doesn't matter.
    pub async fn delete_all<'e>(self, db: impl Executor<'e>) -> Result<u64> {
        let mut sql = Builder::new("DELETE FROM ");
        name(&mut sql, M::TABLE);
        self.write_filters(&mut sql);
        Ok(sql.build().execute(db).await?.rows_affected())
    }
}
