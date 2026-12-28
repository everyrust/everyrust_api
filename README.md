<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/everyrust/everyrust/main/docs/images/everyrust-logo-dark.svg">
    <img src="https://raw.githubusercontent.com/everyrust/everyrust/main/docs/images/everyrust-logo.svg" height="96" alt="Everyrust">
  </picture>
</p>

<h1 align="center">Everyrust API</h1>

<p align="center">APIs in Rust, with the conventions of Rails.</p>

One command makes an app with accounts, a database, mails, a cache, rate limits, tests and a
Dockerfile. Another one adds a model with its table, paths and tests. All of it is normal Rust
code in your app, built on [Axum](https://github.com/tokio-rs/axum),
[SQLx](https://github.com/launchbadge/sqlx) and Postgres.

> [!NOTE]
> This is version 0.1. It works and has tests, but no app runs on it in production yet, and
> names can still change. It is not on crates.io.

## Start

You need Rust 1.94 or newer, and Postgres.

```sh
cargo install --git https://github.com/everyrust/everyrust_api everyrust_api_cli

everyrust-api new my-api
cd my-api
everyrust-api generate scaffold Post title:string body:text user:references
everyrust-api db setup
everyrust-api server
```

Now <http://localhost:3000/docs> shows every path, and `cargo test` passes:

```text
POST    /auth/register                Create an account, and sign in.
POST    /auth/login                   Sign in.
GET     /posts                 token  List the posts, newest first.
POST    /posts                 token  Create a post.
GET     /posts/{id}            token  Show a post.
PUT     /posts/{id}            token  Replace a post.
DELETE  /posts/{id}            token  Delete a post.
…
```

The folder [`examples/blog`](examples) shows everything that these commands make.

## What is in it

| Part        | What you get                                                                    |
| ----------- | ------------------------------------------------------------------------------- |
| Models      | Queries, relations and changes that the compiler checks                         |
| Database    | Transactions that try again, migrations that can be undone, and seeds           |
| Retries     | A request that comes twice is done once                                         |
| Sync        | Rows that devices change offline, with the newest change of each field winning  |
| Accounts    | Register, sign in and out, new password. Argon2id, and tokens that can be ended |
| Input       | Validation, with an answer that names each wrong field                          |
| Mails       | Text and HTML. In the log while you develop, over SMTP in production            |
| Cache       | In memory, or in Redis with one variable                                        |
| Rate limits | For the whole app, and stricter ones for some paths                             |
| Console     | Look at the data and change it                                                  |
| OpenAPI     | A description of the API, made from the code                                    |
| Tests       | Each with a database of its own                                                 |
| Production  | Dockerfile, CI, health checks, logs as JSON, and a clean stop                   |

Jobs that survive a restart, a scheduler, file storage and WebSockets are not there yet.

## Models

```rust
#[derive(Debug, Clone, Serialize, ToSchema, Model)]
#[has_many(comments: super::Comment)]
pub struct Post {
    pub id: Uuid,
    pub title: String,
    pub likes: i32,
    #[belongs_to(super::User)]
    pub user_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
```

`Post` is the table `posts`. Each field is also a constant, so a wrong name or type is an error
of the compiler:

```rust
let popular = Post::query()
    .filter(Post::LIKES.gt(10).or(Post::TITLE.starts_with("Hello")))
    .order_by(Post::LIKES.desc())
    .limit(5)
    .all(&ctx.db)
    .await?;

let post = Post::find(&ctx.db, id).await?;      // 404 if there is none
let post = post.update(&ctx.db, Post::TITLE.set("Hello")).await?;
let author = post.user(&ctx.db).await?;
let count = author.posts().count(&ctx.db).await?;
```

For everything else there is SQL: `sqlx::query_as::<_, Post>("SELECT …")`.

### Transactions

What belongs together goes in a transaction. If one part fails, Postgres undoes all of it:

```rust
transaction!(ctx.db, async |tx| {
    let from = Account::find(&mut *tx, from).await?;
    let to = Account::find(&mut *tx, to).await?;
    if from.cents < cents {
        return Err(Error::Conflict("there is not enough money".to_owned()));
    }
    from.update(&mut *tx, Account::CENTS.set(from.cents - cents)).await?;
    to.update(&mut *tx, Account::CENTS.set(to.cents + cents)).await?;
    Ok(())
})?;
```

Transactions are `SERIALIZABLE`: the result is as if they ran one after another. If two are in
conflict, one of them runs again, so send mails and call other services after it, not in it.
One `create`, `update` or `delete` is a transaction already. So is each migration.

### Requests that come twice

If an answer gets lost, a client can't know if the server did the work. It sends the request
again, and then a bill is there twice. Apps that work offline do this all the time. With
`once!`, a transaction is done only once for each `Idempotency-Key` header:

```rust
async fn create(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    key: IdempotencyKey,
    Input(input): Input<BillInput>,
) -> Result<(StatusCode, Json<Answer>)> {
    let bill = once!(ctx.db, key.of(user.id), async |tx| {
        Bill::create(&mut *tx, (input.clone(), Bill::USER_ID.set(user.id))).await
    })?;
    Ok((StatusCode::CREATED, Json(bill)))
}
```

- The second request gets the first answer again. `bill.is_new()` says which one it is, for
  example to send a mail only once.
- If the work fails, nothing is remembered, so the client can try again with the same key.
- Each user has their own keys. They are kept for 90 days, together with the answers.
- A request without a key works as before.
- It looks at the key, the method and the path, but not at the body. A client needs a new key for
  each new request.

Scaffolds do all of this for create, replace and delete.
[`everyrust_sync`](https://github.com/everyrust/everyrust/tree/main/everyrust_sync) sends such keys
from apps made with Everyrust. An API that you made earlier needs
[the table](everyrust_api_cli/templates/app/migrations/create_idempotency_keys.up.sql) in a
migration.

The compiler doesn't look at the database. If a struct and its table differ, a test finds it.

### Rows that devices change offline

[`everyrust_sync`](https://github.com/everyrust/everyrust/tree/main/everyrust_sync) keeps tables on
each device of a user, and sends each change when there is a connection. `changes` is the server
for them: `POST /changes` takes a change, and `GET /changes?since=…` gives what the other devices
changed, in pages.

```rust
use everyrust_api::changes::{Change, Changes, Feed, Kind, Since};

const CHANGES: Changes = Changes::new(&[Kind::new("product"), Kind::new("bill")]);

async fn list(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    since: Since,
) -> Result<Json<Feed>> {
    Ok(Json(CHANGES.since(&ctx.db, user.id, &since).await?))
}

async fn change(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    key: IdempotencyKey,
    Json(change): Json<Change>,
) -> Result<Json<Answer>> {
    let row = once!(ctx.db, key.of(user.id), async |tx| {
        CHANGES.apply(&mut *tx, user.id, &change).await
    })?;
    Ok(Json(row))
}
```

If two devices changed the same row, the newest change of each field wins. If Ann changed the
name and Bob the stock, both stay. If both changed the name, the one that was made later wins,
even if it comes first.

- **"Newest" is the time on the device** when the user made the change: `at`, in milliseconds.
  The server keeps the time of each field. If two changes have the same time, the one that came
  last wins.
- **A time after the clock of the server counts as its time**, so that a phone with its clock a
  day ahead doesn't win each conflict for a day.
- **A removed row stays removed.** A change to it does nothing, also one that was made after the
  removal. A removal has no time of its own, because nothing comes after it.
- **An app can merge in its own way** for a kind of rows, with `Kind::merge`. The function gets a
  `Merge` with the fields that were `stored`, the fields that were `sent`, and the `newest`: the
  result of "newest wins". It gives the fields of the row, such as with the larger of two numbers.
  A field that it leaves out keeps its newest value. The merge runs only on the server, and the
  devices take its result.
- **The server can change rows too**, with `CHANGES.record` in a transaction, for example for the
  number of a bill. It has the time of the server, and the merge of the kind runs too. The devices
  get it with their next sync.
- **Each row comes whole**, with all of its fields, also those that didn't change. So a table on a
  device can need each one.

Newest wins keeps the value, and not the step. If two devices both do `stock - 1` without a
connection, one step is lost. For a number that several devices count, keep each step as its own
row and add them up. Rows that are only added never conflict.

The rows of each user are only theirs. New apps have the tables; an API that you made earlier needs
[them](everyrust_api_cli/templates/app/migrations/create_synced_rows.up.sql) in a migration.

## Generators

```sh
everyrust-api generate scaffold Post title:string slug:string:unique user:references
everyrust-api generate model Tag name:string
everyrust-api generate migration add_subtitle_to_posts subtitle:string?
everyrust-api generate controller Reports
everyrust-api generate mailer Welcome
```

Types are `string`, `text`, `email`, `url`, `int`, `bigint`, `float`, `bool`, `date`, `datetime`,
`uuid`, `json` and `references`. A `?` means that it can be empty.

Who can use a scaffold:

| Command                | Who can read and change the rows            |
| ---------------------- | ------------------------------------------- |
| With `user:references` | Only the user who made them. Others get 404 |
| Without it             | **Everyone who has an account**             |
| With `--public`        | **Everyone, also without a token**          |

## Cache, mails and limits

Handlers get all of it from `Ctx`:

```rust
let stats = ctx
    .cache
    .fetch("stats", Duration::from_secs(60), || Stats::load(&ctx.db))
    .await?;

ctx.mailer.send_later(mails::welcome(&user)?);

RateLimit::per_minute("search", 30).on(router)
```

`send_later` sends after the answer and tries three times. A mail that waits is lost if the
server crashes.

If the cache can't be reached, the rate limits let requests through.

## Commands

| Command                                         | What it does                                    |
| ----------------------------------------------- | ----------------------------------------------- |
| `server`                                        | Start the server                                |
| `db setup`                                      | Create the database, migrate and seed           |
| `db migrate`, `db rollback --steps 2`, `db status` | Change the database, or undo it              |
| `db seed`, `db reset`, `db drop`                | Fill it, start again, or remove it              |
| `routes`                                        | List the paths                                  |
| `console`                                       | `Post.where(title: "Hi").count`, or `sql SELECT …` |
| `openapi`, `openapi --yaml`                     | Print the description, for clients              |

They are part of your app, so the server needs only its one program: `my_api db migrate`. In
production, the console only reads unless you add `--write`.

## Settings

`config.toml` has what can be public, with a part for each environment. Secrets are only in
variables. While you develop, they can be in `.env`.

| Variable       | What for                                                        |
| -------------- | --------------------------------------------------------------- |
| `DATABASE_URL` | Postgres                                                        |
| `APP_ENV`      | `development`, `test` or `production`                           |
| `APP_URL`      | Links in mails                                                  |
| `SMTP_URL`     | Mails, such as `smtps://user:password@smtp.example.com`         |
| `MAIL_FROM`    | Who sends the mails                                             |
| `REDIS_URL`    | The cache. You need it if more than one server runs             |
| `HOST`, `PORT` | Where the server listens                                        |

Behind a proxy, check `trusted_proxies` in `config.toml`. If it is wrong, the rate limits count
the wrong address.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). The license is [Apache 2.0](LICENSE).
