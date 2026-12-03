# Settings

Most people change settings in the console. Everything there can also be in `meterhouse.toml`, or come from `meterhouse` commands. The file wins over the console, and changes apply within seconds.

| | Settings | Secrets |
|---|---|---|
| Ubuntu | `/etc/meterhouse/meterhouse.toml` | `/etc/meterhouse/secrets.env` |
| macOS | `~/.meterhouse/meterhouse.toml` | `~/.meterhouse/secrets.env` |
| Docker Compose | `config/meterhouse.toml` | `.env` |

Any text setting can name a secret instead, such as `password = "$SMTP_PASSWORD"`. It is then read from the environment or `secrets.env`.

**Vault, OpenBao, Consul or etcd.** Settings and secrets can also come from there, for example to share them between servers. Use the names they have in `secrets.env`, and `meterhouse.toml` for a whole settings file. Then say where they are, in the environment or `secrets.env`. What is on the server itself wins, and changes apply within half a minute.

| | Address | Sign-in |
|---|---|---|
| Vault, OpenBao | `VAULT_URL=https://vault:8200/v1/secret/data/meterhouse` | `VAULT_TOKEN`, or `VAULT_ROLE_ID` and `VAULT_SECRET_ID`, or `VAULT_KUBERNETES_ROLE` |
| Consul | `CONSUL_URL=http://consul:8500/v1/kv/meterhouse` | `CONSUL_TOKEN` |
| etcd | `ETCD_URL=http://etcd:2379/meterhouse` | `ETCD_USER` and `ETCD_PASSWORD` |

Everything at once:

```toml
listen = "0.0.0.0:4100"              # only this needs a restart
public_url = "https://ai.example.com"
time_zone = "Europe/Budapest"        # where days, weeks and months start
keep_days = 400                      # delete requests and the audit log after this, 0 keeps them

# A server of your own. Templates: vllm, sglang, azure, vertex, generic, and mcp for tools.
[providers.gpu1]
template = "vllm"
base_url = "http://10.0.0.5:8000/v1"
default_price = { input = 0.10, output = 0.40 }   # dollars per million tokens

[providers.github]
template = "mcp"
base_url = "https://api.githubcopilot.com/mcp/"
key_env = "GITHUB_TOKEN"

# One that comes with Meterhouse. Several keys have spaces between them, and share the work.
[providers.openai]
key_env = "OPENAI_API_KEY"
pass = true                          # also opens the rest of its API, at /pass/openai. People with a budget can only use files there, and those with a guardrail nothing

# Names people can ask for.
[routes]
fast = ["gpu1/deepseek-ai/DeepSeek-V4-Flash", "openai/gpt-5.5-mini"]           # the first that works
smart = { targets = ["openai/gpt-5.5", "anthropic/claude-opus-5-5"], pick = "balance", weights = [3, 1], timeout = 30 }

# What people may do. See "Rules" in api.md for every kind.
[[rules]]
title = "Monthly budget"
kind = "limit"
who = ["team:Sales"]
measure = "cost"
amount = 500
per = "month"

[[rules]]
kind = "guard"
find = ["email", "card", "secret"]
then = "hide"

[[rules]]
kind = "allow"
who = ["project:website"]
models = ["fast", "tools/github/*"]

[email]
from = "ai@example.com"
from_name = "Meterhouse"
smtp = "smtp.example.com:587"
user = "ai@example.com"
password = "$SMTP_PASSWORD"
# postmark = "$POSTMARK_TOKEN"       # instead of SMTP

[sso]
issuer = "https://login.microsoftonline.com/your-tenant/v2.0"
client_id = "..."
client_secret = "$SSO_SECRET"
title = "Microsoft"                  # on the sign-in button
domains = ["example.com"]            # people who can join by signing in
only = false                         # true turns passwords off
groups_claim = "groups"
roles = { "AI admins" = "admin" }    # group to role
teams = { "Sales team" = "Sales" }   # group to team

[alerts]
to = ["it@example.com", "$SLACK_WEBHOOK"]
limits = true                        # a budget is nearly or fully used
people = true                        # also tell the person or team manager
failures = true                      # a model keeps failing
report = "week"                      # or "month"

[export]
otlp = "https://otel.example.com:4318"
headers = "$OTEL_HEADERS"
people = false                       # add email addresses
```

## HTTPS

Docker Compose sets it up with `DOMAIN=ai.example.com docker compose --profile https up -d`. Elsewhere, put any proxy in front. With [Caddy](https://caddyserver.com), this is the whole `/etc/caddy/Caddyfile`:

```
ai.example.com {
    reverse_proxy 127.0.0.1:4100
}
```

## Vault, Consul and etcd

Meterhouse rereads both files every five seconds, so anything that writes them works. Only a new `DATABASE_URL` needs a restart.

**Vault**, with a template in Vault Agent:

```hcl
template {
  destination = "/etc/meterhouse/secrets.env"
  perms       = "0640"
  contents    = <<EOF
{{ with secret "secret/data/meterhouse" }}{{ range $name, $value := .Data.data }}{{ $name }}={{ $value }}
{{ end }}{{ end }}
EOF
}
```

**Consul**, with consul-template. `settings.ctmpl` is one line, `{{ key "meterhouse/settings" }}`:

```sh
consul-template -template "settings.ctmpl:/etc/meterhouse/meterhouse.toml"
```

**etcd:**

```sh
etcdctl watch meterhouse/settings -- sh -c \
  'etcdctl get --print-value-only meterhouse/settings > /etc/meterhouse/meterhouse.toml'
```

A mistake in a file never stops a running Meterhouse. It keeps the old settings and writes the problem to its log.

## Monitoring

Prometheus finds its metrics at `/metrics`, on the same machine without a key. Elsewhere, send a key that can manage Meterhouse as a bearer token. Logs are JSON, one line per request, which Elasticsearch, Loki and Splunk read as they are.
