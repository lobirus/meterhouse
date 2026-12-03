# Meterhouse plan

A self-hosted AI gateway. One address in front of every model provider, with keys per person and an exact record of tokens and cost.

## Decisions

- **Fully open source, Apache 2.0.** There is no paid or enterprise edition. Every feature ships in this repository.
- **Built from scratch in Rust** with PostgreSQL. One program plus the database. The console will be Vue.
- **Easy install** on macOS, Ubuntu Server 22.04 or newer, and with Docker Compose.
- **Providers are config files**, not code, whenever they speak the OpenAI or Anthropic protocol. See `providers/`.
- **Prompt and response text is never stored** unless a project turns it on (phase 3).
- **Unknown prices stay unknown.** A request with no known price is reported as unpriced, never as free.
- Domain: meterhouse.io (not registered as of 3 December 2026).

## Phases

### 1. Gateway (built)
OpenAI and Anthropic endpoints, streaming, keys per user, projects and tags, usage and cost records, model routes with fallback, Claude and OpenCode Go seats, OpenAI, Anthropic, OpenRouter, Together, Verda, Vercel, vLLM, SGLang and generic servers, installers and Docker Compose.

Done when Claude Code and an OpenAI app both work through it, with tokens and cost recorded.

### 2. Console
Login for admins, managers and users. Teams, dashboards, live usage, logs, filters, exports, scheduled reports, budgets, rate limits and load balancing. Users see their own tokens, managers see their team's cost, admins see everything.

Email for invitations, budget alerts and reports, through any SMTP server or Postmark, with your own sending domain, sender name and address. A custom domain for the console, with HTTPS set up by the Ubuntu installer too.

Done when a manager can see and limit their team's spending.

### 3. Controls
Guardrails, personal-data masking, model and provider allowlists and blocklists, single sign-on, audit log, settings and secrets from Vault, Consul or etcd, Gemini, Bedrock, Azure, Mistral, Groq and DeepSeek.

Done when company rules are enforced on every request.

### 4. Integrations and release
Management API, MCP server, Prometheus, ELK/EFK logs, ready-made Docker images, Kubernetes and documentation.

Done when a stranger can install it and add a provider.

Later: response caching, prompt management, proxying other MCP tools.

## Seat subscriptions

**Claude.** Claude Code can send a person's own login through a gateway, and Anthropic documents which headers must be forwarded. Anthropic's terms also say developers may not "collect, store, or intermediate" Claude logins, and do not say whether a company's internal gateway counts. Ask Anthropic before rolling this out. It is off by default. Logins are forwarded only to Anthropic and never stored, logged or shared.

**OpenCode Go.** Each person signs in with their own account in the browser, and only their keys can use it. The sign-in is kept in the database, so protect its backups. Go is for coding agents, and requests need the agent's own session header, which is forwarded unchanged.
