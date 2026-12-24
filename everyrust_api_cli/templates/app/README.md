# {{ title }}

An API made with [Everyrust API](https://github.com/everyrust/everyrust_api).

## Start

You need Rust and Postgres. If you have no Postgres, `docker compose up -d` starts one. Then
write `DATABASE_URL=postgres://postgres:postgres@localhost/{{ name }}_development` in `.env`.

```sh
cp .env.example .env      # not after `everyrust-api new`, which did it already
everyrust-api db setup
everyrust-api server
```

The paths are at <http://localhost:3000/docs>.

## Work on it

```sh
everyrust-api generate scaffold Post title:string body:text user:references
everyrust-api db migrate
everyrust-api routes
everyrust-api console
cargo test
```

`everyrust-api server` is short for `cargo run -- server`, and so are the others.

| Folder            | What is in it                              |
| ----------------- | ------------------------------------------ |
| `src/models`      | Rows of the database, and what can be sent |
| `src/controllers` | What happens for each path                 |
| `src/mails`       | Mails, as text and HTML                    |
| `src/routes.rs`   | All controllers together                   |
| `src/auth.rs`     | Who sent the request                       |
| `migrations`      | Changes to the database, as SQL            |
| `tests`           | Requests to the app, each with its own database |

## Put it on a server

The `Dockerfile` makes an image with one program. It needs the variables `DATABASE_URL`,
`APP_URL`, `SMTP_URL` and `MAIL_FROM`, and with more than one server also `REDIS_URL`.

1. Run `{{ name }} db migrate` before the new version starts.
2. Start the image. It listens on port 3000.
3. Point the platform to `/health/live` and `/health/ready`.
4. Check `trusted_proxies` in `config.toml`.
