# Settings

Most people change settings in the console. Everything there can also be in `meterhouse.toml`, or come from `meterhouse` commands. The file wins over the console, and changes apply within seconds.

| | Settings | Secrets |
|---|---|---|
| Ubuntu | `/etc/meterhouse/meterhouse.toml` | `/etc/meterhouse/secrets.env` |
| macOS | `~/.meterhouse/meterhouse.toml` | `~/.meterhouse/secrets.env` |
| Docker Compose | `config/meterhouse.toml` | `.env` |

Any text setting can name a secret instead, such as `password = "$SMTP_PASSWORD"`. It is then read from the environment or `secrets.env`.

Everything at once:

```toml
listen = "0.0.0.0:4100"              # only this needs a restart
public_url = "https://ai.example.com"
time_zone = "Europe/Budapest"        # where days, weeks and months start
keep_days = 400                      # delete requests and the audit log after this, 0 keeps them
check_updates = true                 # ask GitHub once a day, and tell administrators about a new version

# A server of your own. Templates: vllm, sglang, azure, vertex, generic, and mcp for tools.
[providers.gpu1]
template = "vllm"
base_url = "http://10.0.0.5:8000/v1"
default_price = { input = 0.10, output = 0.40 }   # dollars per million tokens

[providers.github]
template = "mcp"
base_url = "https://api.githubcopilot.com/mcp/"
key_env = "GITHUB_TOKEN"

[providers.linear]
template = "mcp"
base_url = "https://mcp.linear.app/mcp"
auth = "sign-in"                     # everyone signs in to their own account, under Tools

# One that comes with Meterhouse. Several keys have spaces between them, and share the work.
[providers.openai]
key_env = "OPENAI_API_KEY"
pass = true                          # also opens the rest of its API, at /pass/openai. People with a budget can only use files there, and those with a guardrail nothing

# Names people can ask for.
[routes]
fast = ["gpu1/deepseek-ai/DeepSeek-V4-Flash", "openai/gpt-5.5-mini"]           # the first that works
smart = { targets = ["openai/gpt-5.5", "anthropic/claude-opus-5-5"], pick = "balance", weights = [3, 1], timeout = 30 }
# What each one goes first for: any, short, long, pictures, tools or thinking.
mixed = { targets = ["openai/gpt-5.5-mini", "google/gemini-3.8-flash"], when = ["any", "pictures"] }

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

[archive]                            # a list of all requests every hour, as requests/2026-12-03/14.jsonl
url = "https://s3.eu-central-1.amazonaws.com/your-bucket"   # or anything else that speaks S3
region = "eu-central-1"
access_key = "$S3_ACCESS_KEY"
secret_key = "$S3_SECRET_KEY"
```

## HTTPS

```toml
[https]
domain = "ai.example.com"            # gets and renews a certificate from Let's Encrypt
# certificate = "/etc/meterhouse/cert.pem"   # or your own, for a company network
# private_key = "/etc/meterhouse/key.pem"
# directory = "https://ca.example.com/acme/acme/directory"   # or from your own ACME server
```

On Ubuntu, the installer does this with `--https ai.example.com`. The domain has to lead to the server, with port 443 open, and the certificate takes a few seconds the first time. Changes here need a restart. Docker Compose has its own way: `DOMAIN=ai.example.com docker compose --profile https up -d`.

Any other proxy in front works too. With [Caddy](https://caddyserver.com), this is the whole `/etc/caddy/Caddyfile`:

```
ai.example.com {
    reverse_proxy 127.0.0.1:4100
}
```

## Vault, Consul and etcd

Settings and secrets can also come from there, for example to share them between servers. Use the names they have in `secrets.env`, and `meterhouse.toml` for a whole settings file. Then say where they are, in the environment or `secrets.env`:

| | Address | Sign-in |
|---|---|---|
| Vault, OpenBao | `VAULT_URL=https://vault:8200/v1/secret/data/meterhouse` | `VAULT_TOKEN`, or `VAULT_ROLE_ID` and `VAULT_SECRET_ID`, or `VAULT_KUBERNETES_ROLE` |
| Consul | `CONSUL_URL=http://consul:8500/v1/kv/meterhouse` | `CONSUL_TOKEN` |
| etcd | `ETCD_URL=http://etcd:2379/meterhouse` | `ETCD_USER` and `ETCD_PASSWORD` |

What is on the server itself wins. Changes apply within half a minute, except a new `DATABASE_URL`, which needs a restart. Anything else that writes the two files works as well, because Meterhouse rereads them every five seconds.

A mistake in a file never stops a running Meterhouse. It keeps the old settings and writes the problem to its log.

## Monitoring

Prometheus finds its metrics at `/metrics`, on the same machine without a key. Elsewhere, send a key that can manage Meterhouse as a bearer token. Logs are JSON, one line per request, which Elasticsearch, Loki and Splunk read as they are.
