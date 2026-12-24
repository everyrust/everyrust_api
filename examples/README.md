# Examples

[`blog`](blog) is what these commands make. Nothing in it is written by hand:

```sh
everyrust-api new blog
cd blog
everyrust-api generate scaffold Post title:string body:text published:bool user:references
everyrust-api generate scaffold Comment body:text post:references user:references
everyrust-api generate mailer Welcome
```

Two things differ from an app of your own: it uses the framework of this repository and not the
one from GitHub, and its migrations have simple numbers instead of the time.

```text
blog
├── src
│   ├── main.rs            starts the app
│   ├── app.rs             its name, its paths, and data to start with
│   ├── routes.rs          all controllers together
│   ├── auth.rs            who sent the request
│   ├── models             rows of the database, and what can be sent
│   ├── controllers        what happens for each path
│   └── mails              as text and HTML
├── migrations             changes to the database, and how to undo them
├── tests                  requests to the app, each with its own database
├── config.toml            settings for each environment
├── compose.yaml           Postgres for development
├── Dockerfile             the image for production
└── .github/workflows      tests for each push
```

A good way through it: [the model](blog/src/models/post.rs),
[its controller](blog/src/controllers/posts.rs), [its tests](blog/tests/posts.rs), and then
[the accounts](blog/src/controllers/auth.rs) with their transactions.

To run it, you need Postgres:

```sh
cd examples/blog
cp .env.example .env
cargo run -- db setup
cargo run -- server
```

After a change of the templates, make it again:

```sh
UPDATE_EXAMPLE=1 cargo test -p everyrust_api_cli --test example
```
