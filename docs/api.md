# Meterhouse API

Everything in the console can be done here too. Create a key with "Can also manage Meterhouse" on the Keys page, or with `meterhouse key create you@example.com --manages`, and send it as `Authorization: Bearer mh-…`. It can do what the person it belongs to can do. Bodies and answers are JSON. A problem comes back as `{"error": "…"}`.

Money is in billionths of a dollar, and times look like `2026-12-03T00:00:00Z`.

## Usage

- `GET /api/usage?by=model`: totals. `by` can be `user`, `team`, `project`, `model`, `provider`, `target` (provider/model), `asked` (the name that was asked for), `key`, `app`, `session` (a conversation), `tag`, `api`, `billing`, `outcome` or `error`. Without it, there is one row with everything.
- `GET /api/trend?by=model&step=day&zone=Europe/Budapest`: the same for every `hour`, `day`, `week` or `month`.
- `GET /api/requests?sort=-cost_nanousd&limit=100&offset=0`: single requests.
- `GET /api/requests/{id}/text`: what was asked and answered, if a rule keeps it.

All of them take filters: `from`, `to`, `user`, `team`, `project`, `provider`, `model`, `target`, `asked`, `key`, `app`, `session`, `tag`, `api`, `billing`, `outcome`, `error`, `search`, `min_cost`, `min_tokens` and `min_duration`. Repeat one for several values. Calls to MCP tools are only included with `api=tools` or `by=api`.

`parts` is about how many tokens of the input were instructions, tool definitions, tool results and messages. A request a guardrail changed or stopped has the tag `guardrail:` and the title of the rule.

Apps are known by their `User-Agent`. Yours can send its name as `X-Title`, and `X-Session-Id` to keep the requests of a conversation together.

## People, teams and keys

- `GET /api/people`, `POST /api/people` with `{"email", "role", "team"}`. Roles are `admin`, `viewer`, `manager` and `user`. The answer has a joining `link`.
- `PUT /api/people/{id}` with any of `{"role", "team", "disabled"}`, `POST /api/people/{id}/link` for a new link.
- `GET /api/teams`, `POST /api/teams` with `{"name"}`, `PUT` and `DELETE /api/teams/{id}`.
- `GET /api/keys`, `POST /api/keys` with `{"email", "title", "project", "expires_at", "manages"}`, all optional. The answer has the `key`, which is not shown again.
- `PUT /api/keys/{prefix}` with the fields to change, `DELETE /api/keys/{prefix}` to revoke.

Sign-in services can add and disable people through SCIM 2.0 at `/api/scim/v2`.

## Rules

- `GET /api/rules`, `POST /api/rules`, `PUT` and `DELETE /api/rules/{id}`.

Every rule has `title`, `enabled`, `who` (such as `["team:Sales", "person:ana@example.com", "project:website", "key:mh-abcd1234"]`, or empty for everyone), `models` (such as `["fast", "openai/*", "tools/github/*"]`, or empty for every model) and a `kind`:

- `limit`: `measure` (`cost` in dollars, `tokens`, `requests`, `parallel`), `amount`, `per` (`minute`, `hour`, `day`, `week`, `month`), `each` (`together`, `team`, `person`, `project`, `key`), `then` (`stop`, `warn`).
- `allow` and `block`: only these models, or all but these.
- `guard`: `find` (`email`, `phone`, `card`, `iban`, `ip`, `ssn`, `secret`), `words`, `policy` with a `judge` model, `url` of your own service, `then` (`hide`, `stop`, `note`), `answers`.
- `cache`: `minutes`, `each`, and an `embed` model with how `similar` questions have to be (0.95) to answer those from memory too.
- `keep`: `days` to keep the text of requests.

## Models and providers

- `GET /api/models`: every model with its price per million tokens, and what is known about it.
- `PUT /api/prices` with `{"model": "gpu1/llama", "price": {"input": 0.1, "output": 0.4}}` sets a price of your own, in dollars per million tokens. `null` goes back to the known one.
- `GET /api/routes`, `PUT /api/routes/{name}` with `{"targets": ["openai/gpt-5.5", "anthropic/claude-sonnet-5-5"], "pick": "order"}`. `pick` can be `order`, `balance` (with `weights`), `fastest` or `cheapest`. `when` says what each one goes first for: `any`, `short`, `long`, `pictures`, `tools` or `thinking`. No targets removes the name.
- `GET /api/providers`, `PUT /api/providers/{name}` with `{"settings": {…}, "key": "…"}`, `DELETE /api/providers/{name}` to forget what was saved. A new server needs a `template` (`vllm`, `sglang`, `azure`, `vertex`, `generic`, or `mcp` for tools) and a `base_url` in its settings.
- `GET /api/tools`: the tools of every MCP server. With `"auth": "sign-in"` in its settings, people sign in to a server themselves, on the Tools page. Servers that only let in apps they know also need a `client_id`, and the secret as `key`.

## Prompts

- `GET /api/prompts`, `PUT /api/prompts/{name}` with `{"text"}` adds a version, `DELETE /api/prompts/{name}`.

Requests use one with `"prompt": {"id": "support", "variables": {"customer": "Ana"}}`, in Chat Completions, Responses and Messages. `{{customer}}` in its text is filled in. Add `"version": "3"` to stay with that version.

## Meterhouse itself

- `GET /api/settings`, `PUT /api/settings/{section}` and `POST /api/settings/{section}/test`. Sections are `general`, `email`, `sso`, `alerts`, `export` and `archive`.
- `GET /api/audit?from=…`: who changed what.
- `GET /metrics`: for Prometheus.
