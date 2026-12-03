# Meterhouse plan

A self-hosted AI gateway. One address in front of every model provider, with keys per person and an exact record of tokens and cost.

## Decisions

- **Fully open source, Apache 2.0.** There is no paid or enterprise edition. Every feature ships in this repository.
- **Built from scratch in Rust** with PostgreSQL. One program plus the database. The console is Vue, inside the program.
- **Easy install** on macOS, Ubuntu Server 22.04 or newer, and with Docker Compose.
- **Providers are config files**, not code, whenever they speak the OpenAI or Anthropic protocol. See `providers/`.
- **Prompt and response text is never stored** unless a rule turns it on, and then encrypted.
- **Unknown prices stay unknown.** A request with no known price is reported as unpriced, never as free.
- Domain: meterhouse.io (not registered as of 3 December 2026).

## Built

The gateway, the console, controls and integrations that were planned. [README.md](README.md) lists them.

## Next

- **Try it with real accounts.** Single sign-on, Postmark, Slack, Teams, and most providers have only been tested with stand-ins so far.
- A Helm chart.
- HTTPS set up by the Ubuntu installer.
- Sign-in to MCP servers for each person, through OAuth.
- Google Vertex AI with service accounts.
- Exports of requests to object storage and data warehouses.

## Seat subscriptions

**Claude.** Claude Code can send a person's own login through a gateway, and Anthropic documents which headers must be forwarded. Anthropic's terms also say developers may not "collect, store, or intermediate" Claude logins, and do not say whether a company's internal gateway counts. Ask Anthropic before rolling this out. It is off by default. Logins are forwarded only to Anthropic and never stored, logged or shared.

**OpenCode Go.** Each person signs in inside their coding agent, and the sign-in is forwarded to OpenCode and never stored. For agents that cannot do that, a person can let Meterhouse keep the sign-in. It is encrypted with `METERHOUSE_SECRET`, and only that person's keys can use it. Go is for coding agents, and requests need the agent's own session header, which is forwarded unchanged.

**Shared seats** may come later. The goal is that everyone uses their own.
