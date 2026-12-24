# Contributing

Thank you for helping. For a small fix, open a pull request. For something bigger, such as a new
part of the framework, open an issue first so that we can agree on how it looks for the people
who use it.

## The crates

| Folder                 | What is in it                                                  |
| ---------------------- | -------------------------------------------------------------- |
| `everyrust_api`        | The framework: models, server, cache, mails, console           |
| `everyrust_api_macros` | `#[derive(Model)]` and `#[derive(Changes)]`                    |
| `everyrust_api_cli`    | The command `everyrust-api`. Its `templates` are what it makes |
| `everyrust_api_names`  | `BlogPost` to `blog_posts`, and back                           |

What everyone needs and nobody changes belongs in the framework. What people will want to
change, such as the paths for accounts, belongs in the templates.

## Check your change

The tests need Postgres. Those for Redis only run with `TEST_REDIS_URL`.

```sh
export DATABASE_URL=postgres://localhost/postgres TEST_REDIS_URL=redis://localhost
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
```

After a change of the templates or the generators, also make a whole app and test it. This takes
a few minutes the first time:

```sh
cargo test -p everyrust_api_cli -- --ignored
```

The app in `examples` has to stay the same as what the generators make. This makes it again:

```sh
UPDATE_EXAMPLE=1 cargo test -p everyrust_api_cli --test example
```

To try it by hand, let a new app use your copy of the framework:

```sh
cargo install --path everyrust_api_cli
everyrust-api new my-api --path .
```

## Add a type of field

1. Add it to `Field::parse` in `everyrust_api_cli/src/field.rs`: the Rust type, the type in
   Postgres, the validation, and a value for tests.
2. Add it to the list in `FIELDS` in `main.rs`, and to the README.
3. Use it in `everyrust_api_cli/tests/new_app.rs`.

Everyone who takes part follows the [Code of Conduct](CODE_OF_CONDUCT.md).
