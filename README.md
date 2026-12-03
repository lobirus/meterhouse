# Meterhouse

[![build](https://github.com/lobirus/meterhouse/actions/workflows/build.yml/badge.svg)](https://github.com/lobirus/meterhouse/actions/workflows/build.yml) [![release](https://img.shields.io/github/v/release/lobirus/meterhouse)](https://github.com/lobirus/meterhouse/releases) [![Apache 2.0](https://img.shields.io/badge/licence-Apache_2.0-blue)](LICENSE)

A self-hosted AI gateway. One address in front of OpenAI, Anthropic, OpenRouter, Together, Verda, Vercel and your own vLLM or SGLang servers, with a key for each person and an exact record of tokens and cost.

The web console shows cost, tokens, errors and speed by model, person, project or key. Every list can be filtered, rearranged, saved as a view and exported to Excel or CSV.

![Cost by model in the Meterhouse console](docs/console.png)

Everything is open source under Apache 2.0. There is no paid edition. What comes next is in [PLAN.md](PLAN.md).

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
echo "METERHOUSE_SECRET=$(openssl rand -hex 24)" >> .env   # encrypts saved keys
docker compose up -d
docker compose exec meterhouse meterhouse setup
```

With your own domain, HTTPS is set up for you: `DOMAIN=ai.example.com docker compose --profile https up -d`.

## Set up

**In the browser.** The installer ends with a link. Choose a password, connect your models and get your first key. `meterhouse setup` shows a new link until there is an administrator.

**With commands**, for example from a script. On Ubuntu, use `sudo`.

```sh
echo "$PASSWORD" | meterhouse user add name@example.com --role admin --password-stdin
echo "$OPENROUTER_API_KEY" | meterhouse provider set openrouter --key-stdin
meterhouse route set fast openrouter/deepseek/deepseek-v4-flash
meterhouse key create name@example.com --project website
```

**With files**, for example from Ansible: `meterhouse.toml` and `secrets.env`. They win over what is saved in the console, and changes apply within seconds. With Docker, use `config/meterhouse.toml` and `.env`.

## Connect

The console shows what to set for Claude Code, Codex, Copilot CLI, Hermes, jcode, malac, Oh My Pi, OpenClaw, OpenCode and Pi, when you create a key and under Subscriptions.

**OpenAI apps.** Set the base URL to `http://localhost:4100/v1` and the API key to the Meterhouse key.

**Claude Code**, with any model Meterhouse can reach:

```sh
export ANTHROPIC_BASE_URL=http://localhost:4100
export ANTHROPIC_AUTH_TOKEN=mh-...
export ANTHROPIC_MODEL=gpu1/deepseek-ai/DeepSeek-V4-Flash
export CLAUDE_CODE_ATTRIBUTION_HEADER=0   # lets on-prem servers reuse their prompt cache
```

Models are named `provider/model`. A name that only one provider has works on its own. Add `x-meterhouse-tags: a,b` to a request to tag it.

## Seat subscriptions

People can use subscriptions they already have. They sign in inside their own coding agent, with their own account. Meterhouse passes the sign-in on to that provider and never stores it. A Meterhouse key next to it says whose usage it is.

An administrator turns subscriptions on under Providers. Read "Seat subscriptions" in [PLAN.md](PLAN.md) first.

**Claude.** Sign in to Claude Code as usual and set:

```sh
export ANTHROPIC_BASE_URL=http://localhost:4100
export ANTHROPIC_CUSTOM_HEADERS="x-meterhouse-key: mh-..."
```

**OpenCode Go, in OpenCode.** Run `/connect`, sign in, and add this to `~/.config/opencode/opencode.jsonc`:

```json
{
  "provider": {
    "opencode-go": {
      "options": {
        "baseURL": "http://localhost:4100/opencode-go/v1",
        "headers": { "x-meterhouse-key": "mh-..." }
      }
    }
  }
}
```

**OpenCode Go, in malac:**

```sh
echo mh-... | malac provider add opencode-go --api-key-stdin \
  --base-url http://localhost:4100/opencode-go/v1 --sign-in https://opencode.ai/console/auth
malac provider login opencode-go
```

**OpenCode Go, in agents that cannot sign in themselves,** such as Pi, Hermes, OpenClaw, Codex and Claude Code. Meterhouse keeps the person's sign-in, and only that person's keys can use it. Sign in under Subscriptions in the console, or with a command:

```sh
meterhouse login opencode-go --email name@example.com
```

Go only accepts agents that send a session ID. Copilot CLI and jcode do not, so they work with everything else.

Every provider has an address like these, `/<provider>/v1`. It only uses that provider, so models need no prefix there.

Seat usage is reported separately, at what it would have cost through the API.

## Contribute

[CONTRIBUTING.md](CONTRIBUTING.md) explains how to run Meterhouse from source, and how to add a provider without writing code. Report security problems [privately](SECURITY.md).
