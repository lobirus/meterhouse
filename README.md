# Meterhouse

A self-hosted AI gateway. One address in front of OpenAI, Anthropic, OpenRouter, Together, Verda, Vercel and your own vLLM or SGLang servers, with a key for each person and an exact record of tokens and cost.

Everything is open source under Apache 2.0. There is no paid edition. The web console is next: see [PLAN.md](PLAN.md).

## Install

**Ubuntu Server 22.04 or newer.** Installs PostgreSQL too.

```sh
curl -fsSL https://github.com/lobirus/meterhouse/releases/latest/download/install.sh | sudo sh
```

**macOS 13 or newer.** Needs nothing else installed, and no administrator password.

```sh
curl -fsSL https://github.com/lobirus/meterhouse/releases/latest/download/install.sh | sh
```

Run the same command again to upgrade. Put options after `sh -s --`: `--listen 0.0.0.0:4100` lets other computers connect, and `--uninstall` removes the program and keeps your data. Outside a private network, put HTTPS in front of it.

**Docker Compose**, anywhere Docker runs:

```sh
git clone https://github.com/lobirus/meterhouse && cd meterhouse
docker compose up -d
docker compose exec meterhouse meterhouse key create name@example.com
```

With your own domain, HTTPS is set up for you: `DOMAIN=ai.example.com docker compose --profile https up -d`. Put provider keys in `.env` and copy `install/meterhouse.toml` to `config/` for other settings.

## Connect

Create a key for each person with `meterhouse key create name@example.com --project website` (on Ubuntu, with `sudo`).

**OpenAI apps.** Set the base URL to `http://localhost:4100/v1` and the API key to the Meterhouse key.

**Claude Code**, with any model Meterhouse can reach:

```sh
export ANTHROPIC_BASE_URL=http://localhost:4100
export ANTHROPIC_AUTH_TOKEN=mh-...
export ANTHROPIC_MODEL=gpu1/deepseek-ai/DeepSeek-V4-Flash
export CLAUDE_CODE_ATTRIBUTION_HEADER=0   # lets on-prem servers reuse their prompt cache
```

**malac:** `malac provider add meterhouse --base-url http://localhost:4100/v1 --api-key-stdin`

Models are named `provider/model`. A name that only one provider has works on its own. Add `x-meterhouse-tags: a,b` to a request to tag it.

## Seat subscriptions

Both are off until you enable them in `meterhouse.toml`. Read "Seat subscriptions" in [PLAN.md](PLAN.md) first.

**Claude.** Each person signs in to Claude Code with their own subscription and sets:

```sh
export ANTHROPIC_BASE_URL=http://localhost:4100
export ANTHROPIC_CUSTOM_HEADERS="x-meterhouse-key: mh-..."
```

**OpenCode Go.** Use models named `opencode-go/...` and send your own Go key in the `x-provider-key` header. If you are the only person using this Meterhouse, put the key in `secrets.env` as `OPENCODE_API_KEY` instead, and add this to `meterhouse.toml`:

```toml
[providers.opencode-go]
enabled = true
auth = "bearer"
key_env = "OPENCODE_API_KEY"
```

Go only accepts coding agents that send a session ID, such as OpenCode, Claude Code and Codex.

Seat usage is reported separately, at what it would have cost through the API.

## Add a provider

If it speaks the OpenAI or Anthropic protocol, it needs no code. Add a file to [providers/](providers), using any other as an example, or a `[providers.name]` section to your own `meterhouse.toml`.

## Develop

```sh
docker run -d -e POSTGRES_PASSWORD=dev -p 127.0.0.1:5499:5432 postgres:16-alpine
METERHOUSE_TEST_DATABASE=postgres://postgres:dev@127.0.0.1:5499 cargo test
install/build.sh   # builds the downloads into dist/
```
