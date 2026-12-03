# Changelog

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
