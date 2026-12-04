# Changelog

## 0.4.0 (4 December 2026)

- **New look** for the console, calmer and with more room for numbers.
- See usage by app and conversation, and what fills the input of requests: instructions, tools, their results or messages.
- All filters in a column beside the list, with the number of requests for each choice.
- A model name can have a model for pictures, long requests, short questions, tools or hard thinking.
- Models show how much they can read, what they understand and when they came out. Set a price of your own for any of them.
- Requests that a guardrail changed or stopped are marked, and rules show how often they acted.
- Administrators are told about new versions. Turn it off under Settings.

To upgrade, run the install command again. Keys, usage and settings stay.

## 0.3.0 (4 December 2026)

- **Budgets and limits** for teams, people, projects and keys, in dollars, tokens or requests. **Allowed and blocked models.**
- **Guardrails** hide personal data and secrets from providers, or stop requests by words, a policy or a service of your own.
- **Teams and managers**, single sign-on with OpenID Connect, SCIM, and an audit log.
- **MCP tools** of all your servers at one address, with keys, rules and records. People can sign in to a server with their own account.
- **29 more providers**, among them Google, Vertex AI, Azure, Bedrock, Mistral, Groq, DeepSeek, xAI and Ollama. Prices come from models.dev where a provider does not publish them.
- **More APIs:** images, speech, transcription, reranking, moderation, the Realtime API, and anything else a provider has through `/pass`.
- Codex and other apps that use the Responses API work with every model.
- Model names can balance between models, or pick the fastest or cheapest. Models that keep failing rest. Several keys for a provider share the work.
- Answers can be repeated from memory, also for questions that mean the same.
- Email through SMTP or Postmark, alerts to Slack, Teams and Discord, and weekly or monthly reports.
- Prometheus metrics, OpenTelemetry traces, and a copy of all requests in S3 or similar storage, for data warehouses.
- Prompts that apps use by name, and a page to compare models.
- Keys can expire, and can manage Meterhouse through its [API](https://github.com/lobirus/meterhouse/blob/v0.3.0/docs/api.md).
- **HTTPS** with a free certificate, or your own. On Ubuntu, add `--https ai.example.com` to the install command.
- Settings and secrets can come from [Vault, Consul or etcd](https://github.com/lobirus/meterhouse/blob/v0.3.0/docs/settings.md).
- Ready-made Docker images, and a Helm chart for Kubernetes.

To upgrade, run the install command again. Keys, usage and settings stay.

## 0.2.0 (3 December 2026)

- **Web console.** Set up in the browser, manage people, keys, providers and model names, and see cost, tokens, errors and speed. Lists can be filtered, rearranged, saved as views and exported to Excel and CSV.
- **Subscriptions through your own sign-in.** Coding agents sign in to Claude or OpenCode Go themselves, and Meterhouse passes it on without storing it. Every provider has its own address for this, `/<provider>/v1`.
- The console shows what to set in Claude Code, Codex, Copilot CLI, Hermes, jcode, malac, Oh My Pi, OpenClaw, OpenCode and Pi.
- `meterhouse login` signs in to OpenCode Go in the browser you choose, for agents that cannot sign in themselves.
- Commands to manage people, providers and routes, and `meterhouse setup` for the first administrator.
- Set `METERHOUSE_SECRET` to let Meterhouse save keys and sign-ins, encrypted. The installers do this for you.

To upgrade, run the install command again. Keys, usage and settings stay.

## 0.1.0 (3 December 2026)

First release: a gateway for the OpenAI and Anthropic protocols, with keys per person, tokens and cost for every request, fallback between models, and installers for macOS, Ubuntu and Docker Compose.
