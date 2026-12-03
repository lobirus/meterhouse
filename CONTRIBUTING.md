# Contributing

Bug reports, ideas and pull requests are welcome. For anything bigger than a fix, open an issue first, so nobody builds something that does not fit [the plan](PLAN.md).

Security problems go through [SECURITY.md](SECURITY.md), not a public issue.

## Run it from source

You need Rust 1.86 or newer, Node 24 and Docker.

```sh
docker run -d --name meterhouse-dev -e POSTGRES_PASSWORD=dev -p 127.0.0.1:5499:5432 postgres:16-alpine
(cd web && npm ci && npm run build)
export DATABASE_URL=postgres://postgres:dev@127.0.0.1:5499/postgres METERHOUSE_SECRET=only-for-development
cargo run -- serve
```

`cargo run -- setup`, in a second terminal with the same `export`, prints the link to set it up. For work on the console, `npm run dev` in `web/` shows changes as you save them.

## Before you open a pull request

```sh
cargo clippy --all-targets -- -D warnings
METERHOUSE_TEST_DATABASE=postgres://postgres:dev@127.0.0.1:5499 cargo test
(cd web && npm run build)
```

- Add a test for what you changed. `tests/gateway.rs` runs the real program against a pretend provider.
- Keep the style of the code around your change. The project does not use `cargo fmt`.
- Never change a migration that has been released. Add a new one.
- Add a line to [CHANGELOG.md](CHANGELOG.md) if people will notice the change.

## Add a provider

If it speaks the OpenAI or Anthropic protocol, it needs no code. Copy a file in [providers/](providers) and change it. Say in the pull request that you tried it with a real key, and what you tried.

## Licence

Meterhouse is under [Apache 2.0](LICENSE), and so is everything you contribute to it.
