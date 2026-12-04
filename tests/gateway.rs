//! Runs the real program against a fake provider and a real PostgreSQL.
//!
//! METERHOUSE_TEST_DATABASE=postgres://postgres:dev@127.0.0.1:5499 cargo test

use std::{
    process::{Child, Command, Output, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    body::Bytes,
    extract::{State, ws::WebSocketUpgrade},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use sqlx::{Connection, Executor};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone)]
struct Seen {
    path: String,
    headers: HeaderMap,
    body: Bytes,
}

type Log = Arc<Mutex<Vec<Seen>>>;

fn sse(body: &str) -> Response {
    ([("content-type", "text/event-stream")], body.to_string()).into_response()
}

/// Paths say how the fake provider should behave.
async fn fake(State(log): State<Log>, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let path = uri.path().to_string();
    let request: Value = serde_json::from_slice(&body).unwrap_or_default();
    log.lock().unwrap().push(Seen { path: path.clone(), headers: headers.clone(), body });
    match path.as_str() {
        "/listed/models" => {
            tokio::time::sleep(Duration::from_secs(1)).await;
            axum::Json(json!({"data": [{"id": "bare-name"}]})).into_response()
        }
        "/auth/device/code" => axum::Json(json!({"device_code": "d", "user_code": "AB-CD", "expires_in": 60, "interval": 0,
            "verification_uri_complete": "/device?user_code=AB-CD"})).into_response(),
        // The first token is due for renewal at once.
        "/auth/device/token" if request["device_code"] == "d" => {
            axum::Json(json!({"access_token": "first", "refresh_token": "once", "expires_in": 0})).into_response()
        }
        "/auth/device/token" if request["refresh_token"] == "once" => {
            tokio::time::sleep(Duration::from_millis(300)).await;
            axum::Json(json!({"access_token": "second", "refresh_token": "next", "expires_in": 3600})).into_response()
        }
        "/auth/oauth/revoke" => StatusCode::OK.into_response(),
        "/go/v1/usage" => axum::Json(json!({"usage": {"weekly": {"percent": 30}}})).into_response(),
        // Says the last message again, a few letters at a time.
        "/echo/chat" => {
            let text = request["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().to_string();
            if request["stream"] != true {
                return axum::Json(json!({"choices": [{"message": {"content": text}, "finish_reason": "stop"}]})).into_response();
            }
            let piece = |t: &[u8]| json!({"choices": [{"index": 0, "delta": {"content": std::str::from_utf8(t).unwrap()}}]});
            let pieces: String = text.as_bytes().chunks(3).map(|t| format!("data: {}\n\n", piece(t))).collect();
            sse(&format!("{pieces}data: {}\n\ndata: [DONE]\n\n", json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]})))
        }
        "/echo/embeddings" => {
            let about = |word: &str| request["input"].as_str().unwrap().contains(word) as u8;
            axum::Json(json!({"data": [{"embedding": [about("order"), about("refund"), 0.1]}]})).into_response()
        }
        // One of the two keys is used up.
        "/keys/chat" if headers["authorization"] == "Bearer used-up" => StatusCode::TOO_MANY_REQUESTS.into_response(),
        "/keys/chat" => axum::Json(json!({"choices": []})).into_response(),
        "/down/chat" => (StatusCode::SERVICE_UNAVAILABLE, "{}").into_response(),
        "/slow/chat" => {
            let first = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n";
            let stream = futures_util::stream::iter([Ok::<_, std::io::Error>(first)]).chain(futures_util::stream::pending());
            ([("content-type", "text/event-stream")], axum::body::Body::from_stream(stream)).into_response()
        }
        "/ok/chat" if request["stream"] == true => sse(concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"hel\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1000,\"completion_tokens\":100}}\n\n",
            "data: [DONE]\n\n"
        )),
        "/ok/chat" | "/ok/chat/completions" | "/listed/chat" | "/go/openai/v1/chat/completions"
        | "/go/openai/v1/responses" | "/go/anthropic/v1/messages" => axum::Json(json!({"choices": [{"message": {"content": "hello"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 1000, "completion_tokens": 100}})).into_response(),
        "/claude/messages" => {
            let body = concat!(
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1000,\"output_tokens\":1}}}\n\n",
                "event: ping\ndata: {\"type\":\"ping\"}\n\n",
                "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
                "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":100}}\n\n",
                "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
            );
            let mut r = sse(body);
            r.headers_mut().insert("anthropic-ratelimit-unified-status", "allowed".parse().unwrap());
            r
        }
        // An MCP server that people sign in to, and its sign-in service.
        "/own" if headers.get("authorization").is_none_or(|a| a != "Bearer own-second") => {
            (StatusCode::UNAUTHORIZED, [("www-authenticate", r#"Bearer scope="read""#)]).into_response()
        }
        "/own" if request["method"] == "tools/list" => axum::Json(json!({"id": 1, "result": {"tools": [{"name": "mine"}]}})).into_response(),
        "/own" => axum::Json(json!({"id": 1, "result": {}})).into_response(),
        "/.well-known/oauth-authorization-server" => {
            let site = format!("http://{}", headers["host"].to_str().unwrap());
            axum::Json(json!({"authorization_endpoint": format!("{site}/own/authorize"), "token_endpoint": format!("{site}/own/token"),
                "registration_endpoint": format!("{site}/own/register"), "scopes_supported": ["read", "offline_access"]})).into_response()
        }
        "/own/register" => axum::Json(json!({"client_id": "mh-client"})).into_response(),
        "/own/token" => {
            let form = String::from_utf8(log.lock().unwrap().last().unwrap().body.to_vec()).unwrap();
            assert!(form.contains("client_id=mh-client") && form.contains("resource=http"), "{form}");
            match form.contains("refresh_token=again") {
                true => axum::Json(json!({"access_token": "own-second", "expires_in": 3600})).into_response(),
                false if form.contains("code=good") && form.contains("code_verifier=") => {
                    axum::Json(json!({"access_token": "own-first", "refresh_token": "again", "expires_in": 0})).into_response()
                }
                false => (StatusCode::BAD_REQUEST, axum::Json(json!({"error": "invalid_grant"}))).into_response(),
            }
        }
        // An MCP server that forgets its session once.
        "/mcp" if request["method"] == "initialize" => {
            ([("mcp-session-id", format!("s{}", log.lock().unwrap().len()))], axum::Json(json!({"id": 1, "result": {}}))).into_response()
        }
        "/mcp" if request["id"].is_null() => StatusCode::ACCEPTED.into_response(),
        "/mcp" if request["method"] == "tools/list" => {
            axum::Json(json!({"id": 1, "result": {"tools": [{"name": "find"}, {"name": "erase"}]}})).into_response()
        }
        "/mcp" if headers["mcp-session-id"] == "gone" => StatusCode::NOT_FOUND.into_response(),
        "/mcp" => sse(&format!("data: {}\n\ndata: {}\n\n", json!({"method": "notifications/progress"}),
            json!({"id": 1, "result": {"content": [{"type": "text", "text": format!("{} is bela@example.com", request["params"]["arguments"])}]}}))),
        "/v1/secret/data/mh" if headers["x-vault-token"] == "t" => {
            axum::Json(json!({"data": {"metadata": {}, "data": {"FAKE_KEY": "from-vault", "meterhouse.toml": "[routes]\nfrom-vault = [\"priced/m\"]"}}})).into_response()
        }
        "/google/token" => axum::Json(json!({"access_token": "from-google", "expires_in": 3600})).into_response(),
        "/open/files" => axum::Json(json!({"key": headers["authorization"].to_str().unwrap()})).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Answers every message once, like OpenAI's Realtime API.
async fn voice(State(log): State<Log>, uri: Uri, headers: HeaderMap, socket: WebSocketUpgrade) -> Response {
    log.lock().unwrap().push(Seen { path: uri.to_string(), headers, body: Bytes::new() });
    socket.on_upgrade(async |mut socket| {
        while let Some(Ok(message)) = socket.recv().await {
            let usage = json!({"input_tokens": 30, "output_tokens": 20, "input_token_details": {"cached_tokens": 10}});
            let done = json!({"type": "response.done", "response": {"status": "completed", "usage": usage}});
            socket.send(message).await.unwrap();
            socket.send(done.to_string().into()).await.unwrap();
        }
    })
}

struct Gateway {
    url: String,
    config: std::path::PathBuf,
    process: Child,
    log: Log,
    /// Address of the fake provider.
    up: String,
    key: String,
    http: reqwest::Client,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(self.config.parent().unwrap());
    }
}

/// The program, without the settings of whoever runs the tests.
fn program(config: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_meterhouse"));
    for name in ["DATABASE_URL", "METERHOUSE_SECRET", "METERHOUSE_LISTEN", "METERHOUSE_URL"] {
        command.env_remove(name);
    }
    command.env("METERHOUSE_CONFIG", config);
    command
}

fn meterhouse(config: &std::path::Path, args: &[&str]) -> Output {
    program(config).args(args).output().unwrap()
}

impl Gateway {
    async fn start(name: &str) -> Self {
        Self::with(name, "").await
    }

    /// `more` goes into meterhouse.toml.
    async fn with(name: &str, more: &str) -> Self {
        let server = std::env::var("METERHOUSE_TEST_DATABASE").expect("set METERHOUSE_TEST_DATABASE");
        let db = format!("mh_test_{name}");
        let mut admin = sqlx::PgConnection::connect(&format!("{server}/postgres")).await.unwrap();
        admin.execute(format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)").as_str()).await.unwrap();
        admin.execute(format!("CREATE DATABASE {db}").as_str()).await.unwrap();

        let log = Log::default();
        let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up = format!("http://{}", upstream.local_addr().unwrap());
        let app = Router::new().route("/voice/realtime", get(voice)).fallback(fake).with_state(log.clone());
        tokio::spawn(async move { axum::serve(upstream, app).await.unwrap() });

        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let dir = std::env::temp_dir().join(format!("{db}_{port}"));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("meterhouse.toml");
        let server_table = |name: &str, path: &str, extra: &str| {
            format!("[providers.{name}]\ntemplate = \"generic\"\nbase_url = \"{up}/{path}\"\nendpoints.chat = \"/chat\"\n{extra}\n")
        };
        let text = [
            format!("listen = \"127.0.0.1:{port}\"\n[routes]\nsafe = [\"down/m\", \"priced/m\"]\n"),
            server_table("priced", "ok", "auth = \"bearer\"\nkey_env = \"FAKE_KEY\"\ndefault_price = { input = 1.0, output = 10.0 }"),
            server_table("unpriced", "ok", ""),
            server_table("down", "down", ""),
            server_table("slow", "slow", ""),
            server_table("listed", "listed", ""),
            server_table("echo", "echo", ""),
            server_table("keys", "keys", "key_env = \"TWO_KEYS\""),
            format!("[providers.claude-seat]\nenabled = true\nbase_url = \"{up}/claude\"\n"),
            format!("[providers.anthropic]\nbase_url = \"{up}/claude\"\nkey_env = \"FAKE_KEY\"\n"),
            format!("[providers.opencode-go]\nenabled = true\nbase_url = \"{up}/go\"\nsign_in_url = \"{up}/auth\"\n"),
            "[providers.openai]\nenabled = false\n[providers.openrouter]\nenabled = false\n".into(),
            more.into(),
        ];
        std::fs::write(&config, text.join("\n")).unwrap();
        std::fs::write(dir.join("secrets.env"), format!("DATABASE_URL={server}/{db}\nFAKE_KEY=org-secret\nTWO_KEYS=used-up good\nMETERHOUSE_SECRET=s\n")).unwrap();

        let serve = || program(&config).arg("serve").stdout(Stdio::null()).spawn().unwrap();
        let mut process = serve();
        let url = format!("http://127.0.0.1:{port}");
        let http = reqwest::Client::new();
        for _ in 0..100 {
            if http.get(format!("{url}/healthz")).send().await.is_ok_and(|r| r.status().is_success()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            // Something else can have taken the port for a moment.
            if process.try_wait().unwrap().is_some() {
                process = serve();
            }
        }
        let out = meterhouse(&config, &["key", "create", "Anna@Example.com", "--project", "web"]);
        let key = String::from_utf8(out.stdout).unwrap().trim().to_string();
        assert!(key.starts_with("mh-"), "{}", String::from_utf8_lossy(&out.stderr));
        Self { url, config, process, log, up, key, http }
    }

    fn post(&self, path: &str, body: Value) -> reqwest::RequestBuilder {
        self.http.post(format!("{}{path}", self.url)).json(&body)
    }

    async fn chat(&self, model: &str, stream: bool) -> reqwest::Response {
        let body = json!({"model": model, "stream": stream, "messages": [{"role": "user", "content": "x"}]});
        self.post("/v1/chat/completions", body).bearer_auth(&self.key).send().await.unwrap()
    }

    /// Provider requests, without the model lists fetched in the background.
    fn seen(&self) -> Vec<Seen> {
        self.log.lock().unwrap().iter().filter(|s| !s.path.ends_with("/models")).cloned().collect()
    }

    /// Usage by a grouping, once `requests` records have been written.
    async fn usage(&self, by: &str, requests: i64) -> Vec<Value> {
        for _ in 0..50 {
            let out = meterhouse(&self.config, &["usage", "--by", by, "--json"]);
            let rows: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
            if rows.iter().map(|r| r["requests"].as_i64().unwrap()).sum::<i64>() >= requests {
                return rows;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("usage was never recorded");
    }
}

#[tokio::test]
async fn openai_client_streams_and_is_billed() {
    let g = Gateway::start("openai").await;
    let text = g.chat("priced/m", true).await.text().await.unwrap();
    assert!(text.contains("hel") && text.ends_with("data: [DONE]\n\n"));
    assert!(!text.contains("prompt_tokens"), "the client did not ask for usage");
    assert_eq!(g.chat("unpriced/m", false).await.status(), 200);

    let sent: Value = serde_json::from_slice(&g.seen()[0].body).unwrap();
    assert_eq!((&sent["model"], &sent["stream_options"]["include_usage"]), (&json!("m"), &json!(true)));
    assert_eq!(g.seen()[0].headers["authorization"], "Bearer org-secret");

    let rows = g.usage("provider", 2).await;
    let row = |name: &str| rows.iter().find(|r| r["name"] == name).unwrap().clone();
    // 1000 tokens at $1 and 100 at $10 per million: $0.002
    assert_eq!((&row("priced")["cost_nanousd"], &row("priced")["unpriced"]), (&json!(2_000_000), &json!(0)));
    assert_eq!((&row("unpriced")["input_tokens"], &row("unpriced")["unpriced"]), (&json!(1000), &json!(1)));
    assert_eq!(g.usage("user", 2).await[0]["name"], "anna@example.com");
    assert_eq!(g.usage("project", 2).await[0]["name"], "web");
}

#[tokio::test]
async fn anthropic_client_can_use_an_openai_server() {
    let g = Gateway::start("anthropic").await;
    let body = json!({"model": "priced/m", "max_tokens": 9, "stream": true, "messages": [{"role": "user", "content": "x"}]});
    let r = g.post("/v1/messages", body).header("x-api-key", &g.key).header("x-meterhouse-tags", "b, a").send().await.unwrap();
    let text = r.text().await.unwrap();
    let order = ["message_start", "content_block_start", "\"hel\"", "\"lo\"", "content_block_stop", "end_turn", "message_stop"];
    let mut at = 0;
    for part in order {
        at += text[at..].find(part).unwrap_or_else(|| panic!("{part} missing or out of order in {text}"));
    }
    assert!(text.contains("\"input_tokens\":1000"));
    let mut tags: Vec<_> = g.usage("tag", 2).await.iter().map(|r| r["name"].clone()).collect();
    tags.sort_by_key(|t| t.to_string());
    assert_eq!(tags, ["a", "b"]);
}

#[tokio::test]
async fn a_claude_login_reaches_anthropic_and_nobody_else() {
    let g = Gateway::start("seat").await;
    let login = "Bearer sk-ant-oat01-person";
    let send = |body: &'static str| {
        g.http
            .post(format!("{}/v1/messages?beta=true", g.url))
            .header("authorization", login)
            .header("x-meterhouse-key", &g.key)
            .header("anthropic-beta", "oauth-2025-04-20,other")
            .header("x-app", "cli")
            .header("cookie", "private=1")
            .body(body)
            .send()
    };
    // Odd spacing on purpose: the body must arrive byte for byte.
    let body = r#"{ "model":"claude-opus-5-5",  "stream":true, "system":[{"type":"text","text":"a"}], "x":1.0 }"#;
    let r = send(body).await.unwrap();
    assert_eq!(r.headers()["anthropic-ratelimit-unified-status"], "allowed");
    assert!(r.text().await.unwrap().contains("event: ping"));

    let seen = g.seen().pop().unwrap();
    assert_eq!(seen.body, body.as_bytes());
    assert_eq!(seen.headers["authorization"], login);
    assert_eq!(seen.headers["anthropic-beta"], "oauth-2025-04-20,other");
    assert_eq!(seen.headers["x-app"], "cli");
    for private in ["x-meterhouse-key", "cookie", "x-api-key"] {
        assert!(!seen.headers.contains_key(private), "{private} was forwarded");
    }

    // The same login aimed at other providers stays here.
    for body in [
        r#"{"model":"unpriced/m","messages":[]}"#,
        r#"{"model":"priced/m","messages":[]}"#,
        r#"{"model":"anthropic/claude-opus-5-5","messages":[]}"#,
    ] {
        send(body).await.unwrap().text().await.unwrap();
        let seen = g.seen().pop().unwrap();
        assert!(!format!("{:?}", seen.headers).contains("sk-ant-oat"), "login leaked to {}", seen.path);
        assert!(!format!("{:?}", seen.headers).contains("mh-"), "key leaked to {}", seen.path);
    }

    // Opus 5.5 at $4 and $20 per million: worth $0.006, but nobody is billed for it.
    let rows = g.usage("provider", 4).await;
    let seat = rows.iter().find(|r| r["name"] == "claude-seat").unwrap();
    assert_eq!((&seat["cost_nanousd"], &seat["seat_value_nanousd"]), (&json!(0), &json!(6_000_000)));
}

#[tokio::test]
async fn a_coding_agent_uses_its_own_sign_in() {
    let g = Gateway::start("own_sign_in").await;
    let send = |path: &str, model: &str, header: &'static str, token: &str| {
        let body = json!({"model": model, "messages": [{"role": "user", "content": "x"}]});
        let r = g.post(path, body).header(header, token).header("x-meterhouse-key", &g.key);
        r.header("x-opencode-session", "ses_1").header("x-org-id", "org_1").header("user-agent", "opencode/2").send()
    };
    for (path, model, header, token) in [
        ("/opencode-go/v1/chat/completions", "m", "authorization", "Bearer person"),
        ("/opencode-go/v1/responses", "opencode-go/m", "authorization", "Bearer person"),
        ("/opencode-go/v1/messages", "m", "x-api-key", "person"),
    ] {
        assert_eq!(send(path, model, header, token).await.unwrap().status(), 200, "{path}");
        let seen = g.seen().pop().unwrap();
        assert!(seen.path.starts_with("/go/"));
        assert_eq!(serde_json::from_slice::<Value>(&seen.body).unwrap()["model"], "m");
        assert_eq!(seen.headers["authorization"], "Bearer person");
        for (name, value) in [("x-opencode-session", "ses_1"), ("x-org-id", "org_1"), ("user-agent", "opencode/2")] {
            assert_eq!(seen.headers[name], value);
        }
        assert!(!seen.headers.contains_key("x-api-key") && !format!("{:?}", seen.headers).contains("mh-"), "{path}");
    }

    // It counts for the person whose key it came with.
    assert_eq!(g.usage("user", 3).await[0]["name"], "anna@example.com");

    // Without the provider's own address, nobody knows whose sign-in this is. A Claude login is never Go's.
    let refused = [("/v1/chat/completions", "Bearer person"), ("/opencode-go/v1/chat/completions", "Bearer sk-ant-oat01-x")];
    for (path, token) in refused {
        assert_eq!(send(path, "opencode-go/m", "authorization", token).await.unwrap().status(), 401);
    }
    // A provider that Meterhouse has a key for does not get the person's sign-in.
    send("/priced/v1/chat/completions", "m", "authorization", "Bearer person").await.unwrap();
    let seen = g.seen().pop().unwrap();
    assert!(!format!("{:?}", seen.headers).contains("person"), "sign-in leaked to {}", seen.path);
    assert_eq!(g.seen().len(), 4, "the refused requests stayed here");
}

// The command and the fake sign-in page have to run at the same time.
#[tokio::test(flavor = "multi_thread")]
async fn a_browser_sign_in_works_for_its_owner_only() {
    let g = Gateway::start("sign_in").await;
    assert_eq!(g.chat("opencode-go/m", false).await.status(), 401, "nobody has signed in yet");
    let out = meterhouse(&g.config, &["login", "opencode-go"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("/device?user_code=AB-CD") && text.contains("anna@example.com"), "{text} {}", String::from_utf8_lossy(&out.stderr));

    // Both requests need a new token, but a refresh token only works once.
    let (a, b) = tokio::join!(g.chat("opencode-go/m", false), g.chat("opencode-go/m", false));
    assert_eq!((a.status().as_u16(), b.status().as_u16()), (200, 200));
    let seen = g.seen();
    assert_eq!(seen.iter().filter(|s| s.path == "/auth/device/token").count(), 2, "one sign-in and one renewal");
    let chats: Vec<_> = seen.iter().filter(|s| s.path.starts_with("/go/openai")).collect();
    assert!(chats.len() == 2 && chats.iter().all(|s| s.headers["authorization"] == "Bearer second"));

    let out = meterhouse(&g.config, &["key", "create", "ben@example.com"]);
    let ben = String::from_utf8(out.stdout).unwrap();
    let body = json!({"model": "opencode-go/m", "messages": []});
    let r = g.post("/v1/chat/completions", body).bearer_auth(ben.trim()).send().await.unwrap();
    assert_eq!(r.status(), 401, "Ben has not signed in");

    assert!(!meterhouse(&g.config, &["logout", "opencode-go"]).status.success(), "two people, so it must ask whose");
    assert!(meterhouse(&g.config, &["logout", "opencode-go", "--email", "anna@example.com"]).status.success());
    assert_eq!(g.chat("opencode-go/m", false).await.status(), 401);
}

#[tokio::test]
async fn failures_are_handled() {
    let g = Gateway::start("failures").await;
    assert_eq!(g.chat("bare-name", false).await.status(), 200, "model lists are loaded before the first request");
    // A route moves on to the next provider.
    let r = g.chat("safe", false).await;
    assert_eq!((r.status().as_u16(), r.headers()["x-meterhouse-served-by"].to_str().unwrap()), (200, "priced/m"));

    // A client that leaves mid-answer is recorded, with its cost unknown rather than zero.
    let mut r = g.chat("slow/m", true).await;
    r.chunk().await.unwrap();
    drop(r);
    let rows = g.usage("provider", 3).await;
    assert_eq!(rows.iter().find(|r| r["name"] == "slow").unwrap()["unpriced"], 1);

    assert_eq!(g.chat("nothing", false).await.status(), 404);
    assert_eq!(g.post("/v1/chat/completions", json!({})).bearer_auth("mh-wrong").send().await.unwrap().status(), 401);
    let out = meterhouse(&g.config, &["key", "revoke", &g.key[..11]]);
    assert!(out.status.success());
    assert_eq!(g.chat("priced/m", false).await.status(), 401, "revoked keys stop at once");
}

/// A browser signed in to the console.
struct Browser<'a> {
    g: &'a Gateway,
    cookie: String,
}

impl Browser<'_> {
    async fn send(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let request = self.g.http.request(method.parse().unwrap(), format!("{}/api/{path}", self.g.url));
        let request = if body.is_null() { request } else { request.json(&body) };
        let r = request.header("cookie", &self.cookie).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or_default())
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.send("GET", path, Value::Null).await;
        assert_eq!(status, 200, "{path}: {body}");
        body
    }
}

/// Uses a link such as http://host/join#token to choose a password.
async fn join<'a>(g: &'a Gateway, link: &str, email: &str) -> Browser<'a> {
    let token = link.trim().split_once('#').unwrap().1;
    let body = json!({"token": token, "email": email, "password": "correct horse"});
    let r = g.post("/api/accept", body.clone()).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    assert_eq!(g.post("/api/accept", body).send().await.unwrap().status(), 400, "a link works once");
    Browser { g, cookie }
}

#[tokio::test]
async fn the_console_sets_up_and_respects_roles() {
    let g = Gateway::start("console").await;
    let nobody = Browser { g: &g, cookie: String::new() };
    assert_eq!(nobody.get("me").await["setup"], true);
    for path in ["keys", "people", "providers", "requests", "subscriptions", "routes", "models"] {
        assert_eq!(nobody.send("GET", path, Value::Null).await.0, 401, "{path} needs a sign-in");
    }

    let out = meterhouse(&g.config, &["setup"]);
    let admin = join(&g, &String::from_utf8(out.stdout).unwrap(), "boss@example.com").await;
    assert_eq!(admin.get("me").await["me"]["role"], "admin");
    assert!(!meterhouse(&g.config, &["setup"]).status.success(), "setup happens once");

    // A provider added in the console works at once, and keeps its key to itself.
    let up = g.up.clone();
    let settings = json!({"template": "vllm", "base_url": format!("{up}/ok"), "title": "GPU 1"});
    let (status, body) = admin.send("PUT", "providers/gpu1", json!({"settings": settings, "key": "gpu-secret"})).await;
    assert_eq!((status, body), (200, Value::Null));
    assert_eq!(admin.send("PUT", "routes/coder", json!(["down/m", "gpu1/m"])).await.0, 200);
    assert_eq!(g.chat("coder", false).await.status(), 200);
    assert_eq!(g.seen().last().unwrap().headers["authorization"], "Bearer gpu-secret");
    let providers = admin.get("providers").await;
    assert!(!providers.to_string().contains("gpu-secret") && !providers.to_string().contains("org-secret"));

    // Mistakes and settings from the file are refused.
    for (name, change) in [
        ("gpu2", json!({"settings": {"template": "vllm"}})),
        ("priced", json!({"settings": {"enabled": false}})),
        ("priced", json!({"key": "other"})),
        ("Bad Name", json!({})),
    ] {
        assert_eq!(admin.send("PUT", &format!("providers/{name}"), change).await.0, 400, "{name}");
    }
    // The command line changes the same settings, and the running gateway notices.
    let out = meterhouse(&g.config, &["route", "set", "from-cli", "gpu1/m"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(g.chat("from-cli", false).await.status(), 200);

    // Anna sees her own usage and nobody else's, and manages nothing.
    let (_, link) = admin.send("POST", "people", json!({"email": "anna@example.com", "role": "user"})).await;
    let anna = join(&g, link["link"].as_str().unwrap(), "ignored@example.com").await;
    assert_eq!(anna.get("me").await["me"]["email"], "anna@example.com");
    for (method, path, body) in [
        ("GET", "audit", Value::Null),
        ("POST", "rules", json!({"kind": "block", "models": ["*"]})),
        ("GET", "providers", Value::Null),
        ("PUT", "providers/gpu1", json!({"settings": {"enabled": false}})),
        ("PUT", "routes/coder", json!([])),
        ("POST", "people", json!({"email": "x@example.com", "role": "admin"})),
    ] {
        assert_eq!(anna.send(method, path, body).await.0, 403, "{path}");
    }
    assert_eq!(anna.get("people").await.as_array().unwrap().len(), 1);
    let (_, boss_key) = admin.send("POST", "keys", json!({})).await;
    let body = json!({"model": "gpu1/m", "messages": []});
    g.post("/v1/chat/completions", body).bearer_auth(boss_key["key"].as_str().unwrap()).send().await.unwrap();
    g.usage("user", 3).await;
    assert_eq!(admin.get("requests").await.as_array().unwrap().len(), 3);
    assert_eq!(anna.get("requests").await.as_array().unwrap().len(), 2);
    let from = "2020-01-01T00:00:00Z";
    let by_user = anna.get(&format!("usage?by=user&from={from}")).await;
    assert_eq!((by_user.as_array().unwrap().len(), &by_user[0]["name"]), (1, &json!("anna@example.com")));
    for step in ["hour", "day", "week", "month"] {
        let trend = anna.get(&format!("trend?by=provider&step={step}&zone=Europe/Budapest&from={from}")).await;
        assert_eq!((&trend[0]["name"], &trend[0]["requests"]), (&json!("gpu1"), &json!(2)));
    }
    // Filters combine, and a repeated one matches any of its values.
    for (filter, found) in [
        ("user=anna@example.com&user=boss@example.com", 3),
        ("user=boss@example.com&search=GPU1", 1),
        ("provider=gpu1&model=m&target=gpu1/m&project=web&project=(none)&tag=(none)&billing=metered&outcome=ok", 3),
        ("min_tokens=1100&min_duration=0&sort=-duration_ms", 3),
        ("min_tokens=1101", 0),
        ("min_cost=999000000000", 0),
        ("to=2020-01-01T00:00:00Z", 0),
        ("sort=email&limit=2&offset=2", 1),
    ] {
        assert_eq!(admin.get(&format!("requests?{filter}")).await.as_array().unwrap().len(), found, "{filter}");
    }
    assert_eq!(admin.get("requests?sort=-email").await[0]["email"], "boss@example.com");
    assert_eq!(admin.send("GET", "requests?sort=id;drop", Value::Null).await.0, 400);
    assert_eq!(anna.send("PUT", "preferences", json!({"theme": "dark"})).await.0, 200);
    assert_eq!(anna.get("me").await["preferences"], json!({"theme": "dark"}));
    let boss_prefix = &boss_key["key"].as_str().unwrap()[..11];
    assert_eq!(anna.send("DELETE", &format!("keys/{boss_prefix}"), Value::Null).await.0, 403, "not her key");

    // Viewers and managers see more than they may change.
    let invite = async |email: &str, role: &str| {
        let (_, made) = admin.send("POST", "people", json!({"email": email, "role": role, "team": "Sales"})).await;
        join(&g, made["link"].as_str().unwrap(), email).await
    };
    let (vic, mia) = (invite("vic@example.com", "viewer").await, invite("mia@example.com", "manager").await);
    assert_eq!(admin.send("PUT", "settings/email", json!({"from": "ai@example.com", "postmark": "post-secret"})).await.0, 200);
    assert_eq!(admin.send("PUT", "settings/alerts", json!({"to": ["https://hooks.example.com/hook-secret"]})).await.0, 200);
    let audit = vic.get("audit").await.to_string();
    assert!(audit.contains("hooks.example.com") && !audit.contains("hook-secret") && !audit.contains("post-secret"));
    let key = format!("keys/{boss_prefix}");
    for (who, change) in [(&vic, "DELETE"), (&mia, "DELETE"), (&vic, "PUT")] {
        assert_eq!(who.send(change, &key, json!({})).await.0, 403);
    }
    assert_eq!(admin.send("PUT", &key, json!({"title": "CI", "expires_at": "2099-01-01T00:00:00Z"})).await.0, 200);
    assert_eq!(admin.send("PUT", &key, json!({"project": "web"})).await.0, 200);
    let keys = admin.get("keys").await;
    let key = keys.as_array().unwrap().iter().find(|k| k["prefix"] == *boss_prefix).unwrap();
    assert_eq!((&key["title"], &key["project"], &key["expires_at"]), (&json!("CI"), &json!("web"), &json!("2099-01-01T00:00:00Z")));
    let limit = |amount: i64| json!({"title": amount.to_string(), "kind": "limit", "measure": "cost", "amount": amount, "who": ["team:Sales"]});
    assert_eq!(admin.send("POST", "rules", limit(1)).await.0, 200);
    assert_eq!(mia.send("POST", "rules", limit(2)).await.0, 200);
    for rule in mia.get("rules").await.as_array().unwrap() {
        let status = if rule["title"] == "1" { 403 } else { 200 };
        assert_eq!(mia.send("PUT", &format!("rules/{}", rule["id"]), limit(3)).await.0, status, "{rule}");
        assert_eq!(mia.send("DELETE", &format!("rules/{}", rule["id"]), Value::Null).await.0, status, "{rule}");
    }

    // Disabling someone stops their keys and signs them out.
    let people = admin.get("people").await;
    let id = |email: &str| people.as_array().unwrap().iter().find(|p| p["email"] == email).unwrap()["id"].to_string();
    assert_eq!(admin.send("PUT", &format!("people/{}", id("boss@example.com")), json!({"role": "user"})).await.0, 400);
    assert_eq!(admin.send("PUT", &format!("people/{}", id("anna@example.com")), json!({"disabled": true})).await.0, 200);
    assert_eq!(anna.get("me").await["me"], Value::Null);
    assert_eq!(g.chat("gpu1/m", false).await.status(), 401);

    let login = |password: &str| g.post("/api/login", json!({"email": "Boss@example.com", "password": password})).send();
    assert_eq!(login("correct horse").await.unwrap().status(), 200);
    for _ in 0..10 {
        assert_eq!(login("wrong password").await.unwrap().status(), 401);
    }
    assert_eq!(login("correct horse").await.unwrap().status(), 429, "guessing is stopped");
}

#[tokio::test]
async fn shared_settings_come_from_vault() {
    let g = Gateway::start("shared").await;
    assert_eq!(g.chat("from-vault", false).await.status(), 404);
    let file = g.config.with_file_name("secrets.env");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text}VAULT_URL={}/v1/secret/data/mh\nVAULT_TOKEN=t\n", g.up)).unwrap();
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(g.chat("from-vault", false).await.status(), 200);
    assert_eq!(g.seen().last().unwrap().headers["authorization"], "Bearer org-secret", "what is on the server wins");
}

#[tokio::test]
async fn https_with_your_own_certificate() {
    let dir = std::env::temp_dir().join("mh_test_certificate");
    std::fs::create_dir_all(&dir).unwrap();
    let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    let args = ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost"];
    assert!(Command::new("openssl").args(args).arg("-keyout").arg(&key).arg("-out").arg(&cert).output().unwrap().status.success());
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let g = Gateway::with("https", &format!("[https]\nlisten = \"127.0.0.1:{port}\"\ncertificate = {cert:?}\nprivate_key = {key:?}")).await;
    let http = reqwest::Client::builder().danger_accept_invalid_certs(true).build().unwrap();
    let reply = http.get(format!("https://localhost:{port}/v1/models")).bearer_auth(&g.key).send().await.unwrap();
    assert_eq!((reply.status().as_u16(), reply.version()), (200, reqwest::Version::HTTP_2));
}

#[tokio::test]
async fn google_cloud_gets_short_lived_tokens() {
    let g = Gateway::start("google").await;
    let pem = Command::new("openssl").args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"]).output().unwrap();
    let account = json!({"client_email": "a@b", "private_key": String::from_utf8(pem.stdout).unwrap(), "token_uri": format!("{}/google/token", g.up)});
    let mut set = program(&g.config);
    set.args(["provider", "set", "gcp", "--template", "vertex", "--url", &format!("{}/ok", g.up), "--key-stdin"]);
    let mut set = set.stdin(Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut set.stdin.take().unwrap(), format!("{account:#}").as_bytes()).unwrap();
    assert!(set.wait().unwrap().success());
    tokio::time::sleep(Duration::from_secs(6)).await;
    for _ in 0..2 {
        assert_eq!(g.chat("gcp/google/gemini-3.8-flash", false).await.status(), 200);
        assert_eq!(g.seen().last().unwrap().headers["authorization"], "Bearer from-google");
    }
    let asked: Vec<_> = g.seen().into_iter().filter(|s| s.path == "/google/token").collect();
    assert_eq!(asked.len(), 1, "a token is used again");
    assert!(String::from_utf8_lossy(&asked[0].body).contains("&assertion="));
}

/// The text of an answer in OpenAI's protocol, streamed or not.
fn words(body: &str) -> String {
    let parts = body.lines().map(|l| l.strip_prefix("data: ").unwrap_or(l)).filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let text = |v: &Value| ["delta", "message"].iter().find_map(|f| v["choices"][0][f]["content"].as_str().map(String::from));
    parts.filter_map(|v| text(&v)).collect()
}

#[tokio::test]
async fn rules_limit_people_and_protect_data() {
    let rules = r#"
        time_zone = "Europe/Budapest"
        [[rules]]
        kind = "block"
        models = ["unpriced/*"]
        [[rules]]
        kind = "limit"
        title = "Trial"
        who = ["project:web"]
        models = ["priced/*"]
        measure = "cost"
        amount = 0.003
        [[rules]]
        kind = "limit"
        models = ["listed/*"]
        measure = "requests"
        amount = 2
        per = "day"
        each = "person"
        [[rules]]
        kind = "guard"
        models = ["echo/*"]
        find = ["email", "secret"]
        [[rules]]
        kind = "guard"
        models = ["echo/*"]
        words = ["forbidden"]
        then = "stop"
        [[rules]]
        kind = "guard"
        models = ["echo/checked"]
        words = ["shy"]
        answers = true
        [[rules]]
        kind = "cache"
        models = ["keys/*"]
        minutes = 5
        [[rules]]
        kind = "cache"
        models = ["echo/faq"]
        minutes = 5
        embed = "echo/embed"
        [[rules]]
        kind = "keep"
        models = ["echo/*"]
        days = 3
    "#;
    // Tables in TOML come before lists of tables, so the time zone goes first.
    let (zone, rules) = rules.trim_start().split_once('\n').unwrap();
    let g = Gateway::with("rules", rules).await;
    let text = std::fs::read_to_string(&g.config).unwrap();
    std::fs::write(&g.config, format!("{zone}\n{text}")).unwrap();
    let say = |model: &str, text: &str, stream: bool| {
        let body = json!({"model": model, "stream": stream, "messages": [{"role": "user", "content": text}]});
        g.post("/v1/chat/completions", body).bearer_auth(&g.key).send()
    };

    assert_eq!(g.chat("unpriced/m", false).await.status(), 403);
    assert_eq!(g.chat("priced/m", false).await.status(), 200);
    assert_eq!(g.chat("priced/m", true).await.text().await.unwrap().matches("hel").count(), 1);
    let stopped = g.chat("priced/m", false).await;
    assert_eq!((stopped.status().as_u16(), stopped.headers()["x-should-retry"].as_bytes()), (429, &b"false"[..]));
    let message = stopped.text().await.unwrap();
    assert!(message.contains("$0.003 per month (Trial)"), "{message}");
    for expected in [200, 200, 429] {
        assert_eq!(g.chat("listed/bare-name", false).await.status(), expected);
    }
    // A limit on one model leaves the others of a name.
    assert_eq!(g.chat("safe", false).await.status(), 503);

    // The provider never sees the address, and the person gets it back.
    let secret = format!("sk-ant-api03-{}", "x".repeat(30));
    for stream in [false, true] {
        let question = format!("mail ana@example.com with {secret} [now]");
        let reply = say("echo/m", &question, stream).await.unwrap().text().await.unwrap();
        assert_eq!(words(&reply), question, "{reply}");
        let seen = String::from_utf8(g.seen().last().unwrap().body.to_vec()).unwrap();
        assert!(seen.contains("[EMAIL_1]") && seen.contains("[SECRET_1]") && !seen.contains("ana@") && !seen.contains(&secret));
        assert_eq!(words(&say("echo/checked", "a shy word", stream).await.unwrap().text().await.unwrap()), "a [WORD_1] word".replace("[WORD_1]", "shy"));
    }
    let before = g.seen().len();
    let r = say("echo/m", "this is Forbidden", false).await.unwrap();
    assert_eq!((r.status().as_u16(), g.seen().len()), (400, before));

    // The used-up key is skipped, and the second answer comes from memory.
    for cached in [false, true, false] {
        let r = if cached { say("keys/m", "same", false) } else { say("keys/m", &format!("{}", g.seen().len()), false) };
        let r = r.await.unwrap();
        assert_eq!(r.status(), 200);
    }
    let first = say("keys/m", "same", false).await.unwrap();
    assert_eq!(first.headers()["x-meterhouse-cache"], "hit");
    for (question, answer) in [("where is my order", "where is my order"), ("the order, where is it", "where is my order"), ("a refund", "a refund")] {
        assert_eq!(words(&say("echo/faq", question, false).await.unwrap().text().await.unwrap()), answer);
    }
    assert_eq!(say("keys/m", "last", false).await.unwrap().status(), 200);
    assert_eq!(g.seen().last().unwrap().headers["authorization"], "Bearer good");
}

#[tokio::test]
async fn requests_show_who_asked_and_what_filled_them() {
    let g = Gateway::with("shape", r#"
        [routes.sight]
        targets = ["echo/m", "priced/m"]
        when = ["any", "pictures"]
        [[rules]]
        kind = "guard"
        title = "Private"
        models = ["echo/*"]
        find = ["email"]
    "#).await;
    let out = meterhouse(&g.config, &["setup"]);
    let admin = join(&g, &String::from_utf8(out.stdout).unwrap(), "boss@example.com").await;

    assert_eq!(g.chat("sight", false).await.status(), 200);
    let picture = json!([{"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}]);
    let body = json!({"model": "sight", "messages": [{"role": "system", "content": "x".repeat(400)}, {"role": "user", "content": picture}]});
    let ask = g.post("/v1/chat/completions", body).bearer_auth(&g.key).header("x-title", "Support bot").header("x-session-id", "s1");
    assert_eq!(ask.send().await.unwrap().status(), 200);
    assert_eq!(g.seen().iter().map(|s| s.path.as_str()).collect::<Vec<_>>(), ["/echo/chat", "/ok/chat"]);
    let body = json!({"model": "echo/m", "messages": [{"role": "user", "content": "mail ana@example.com"}]});
    assert_eq!(g.post("/v1/chat/completions", body).bearer_auth(&g.key).send().await.unwrap().status(), 200);

    g.usage("user", 3).await;
    let found = admin.get("requests?session=s1&app=Support%20bot&asked=sight").await;
    let parts: Vec<i64> = serde_json::from_value(found[0]["parts"].clone()).unwrap();
    assert!(parts.iter().sum::<i64>().abs_diff(1000) < 4 && parts[0] > parts[3] && parts[1] == 0, "{parts:?}");
    let from = "from=2020-01-01T00:00:00Z";
    for (by, name, count) in [("app", "Support bot", 1), ("session", "s1", 1), ("asked", "sight", 2), ("tag", "guardrail:Private", 1)] {
        let rows = admin.get(&format!("usage?by={by}&{from}")).await;
        let row = rows.as_array().unwrap().iter().find(|r| r["name"] == name).unwrap_or_else(|| panic!("{by}: {rows}"));
        assert_eq!(row["requests"], count, "{by}");
    }

    // A price of one's own counts from the next request on.
    let settings = json!({"template": "vllm", "base_url": format!("{}/ok", g.up)});
    assert_eq!(admin.send("PUT", "providers/gpu1", json!({"settings": settings})).await.0, 200);
    let price = json!({"input": 2.0, "output": 10.0, "cache_read": 2.0, "cache_write": 2.0});
    for (model, price, status) in [("gpu1/m", &price, 200), ("priced/m", &price, 400), ("nobody/m", &price, 400), ("gpu1/m", &json!({"input": -1.0, "output": 1.0}), 400)] {
        assert_eq!(admin.send("PUT", "prices", json!({"model": model, "price": price})).await.0, status, "{model} {price}");
    }
    assert_eq!(g.chat("gpu1/m", false).await.status(), 200);
    g.usage("user", 4).await;
    assert_eq!(admin.get("requests?provider=gpu1").await[0]["cost_nanousd"], 3_000_000);
    assert_eq!(admin.send("PUT", "prices", json!({"model": "gpu1/m", "price": null})).await.0, 200);
}

#[tokio::test]
async fn tools_follow_rules_and_keys_can_manage() {
    let rules = r#"
        [[rules]]
        kind = "block"
        models = ["tools/crm/erase", "part/secret"]
        [[rules]]
        kind = "allow"
        models = ["priced/*", "open/*", "part/*", "guarded/*"]
        [[rules]]
        kind = "guard"
        models = ["tools/*"]
        find = ["email", "card"]
        answers = true
        [[rules]]
        kind = "guard"
        models = ["guarded/one"]
        find = ["email"]
        [[rules]]
        kind = "limit"
        models = ["priced/*", "open/*"]
        measure = "cost"
        amount = 1000
    "#;
    let g = Gateway::with("tools", rules).await;
    let up = g.up.clone();
    let admin = join(&g, &String::from_utf8(meterhouse(&g.config, &["setup"]).stdout).unwrap(), "boss@example.com").await;
    let add = async |name: &str, settings: Value| {
        admin.send("PUT", &format!("providers/{name}"), json!({"settings": settings, "key": "tool-secret"})).await
    };
    assert_eq!(add("crm", json!({"template": "mcp", "base_url": format!("{up}/mcp")})).await.0, 200);
    assert_eq!(add("tools", json!({"template": "mcp", "base_url": "http://x"})).await.0, 400, "rules tell tools by that name");

    let ask = async |path: &str, method: &str, params: Value| {
        let body = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params});
        let reply: Value = g.post(path, body).bearer_auth(&g.key).send().await.unwrap().json().await.unwrap();
        assert_eq!(reply["id"], 7);
        reply["result"].clone()
    };
    assert_eq!(g.post("/mcp", json!({"id": 1, "method": "ping"})).send().await.unwrap().status(), 401);
    let tools = ask("/mcp", "tools/list", json!({})).await;
    assert_eq!(tools, json!({"tools": [{"name": "crm__find"}]}), "what is blocked is not there");
    let found = ask("/mcp", "tools/call", json!({"name": "crm__find", "arguments": {"name": "ana@example.com"}})).await;
    assert_eq!(found["content"][0]["text"], r#"{"name":"ana@example.com"} is [EMAIL_2]"#);
    let sent = g.seen().last().unwrap().clone();
    assert_eq!(sent.headers["authorization"], "Bearer tool-secret");
    assert!(String::from_utf8_lossy(&sent.body).contains("[EMAIL_1]"));
    ask("/mcp/crm", "tools/call", json!({"name": "find", "arguments": {"card": 4242424242424242_i64}})).await;
    assert!(String::from_utf8_lossy(&g.seen().last().unwrap().body).contains(r#""card":"[CARD_1]""#));
    let sent = g.seen().last().unwrap().clone();
    assert_eq!(ask("/mcp/crm", "tools/call", json!({"name": "erase"})).await["isError"], true);
    assert_eq!(g.seen().last().unwrap().body, sent.body, "nothing was sent");

    // People sign in to some servers themselves.
    let settings = json!({"template": "mcp", "base_url": format!("{up}/own"), "auth": "sign-in"});
    assert_eq!(admin.send("PUT", "providers/wiki", json!({"settings": settings})).await.0, 200);
    let start = async || {
        let link = admin.send("POST", "tools/wiki/sign-in", json!({})).await.1["link"].as_str().unwrap().to_string();
        assert!(link.contains("/own/authorize?") && link.contains("scope=read+offline_access") && link.contains("code_challenge="), "{link}");
        link.split("state=").nth(1).unwrap().split('&').next().unwrap().to_string()
    };
    let wiki = async || admin.get("tools").await.as_array().unwrap().iter().find(|s| s["name"] == "wiki").unwrap().clone();
    let state = start().await;
    assert_eq!(admin.send("POST", "tools/sign-in", json!({"state": state, "code": "bad"})).await.0, 400);
    assert_eq!(admin.send("POST", "tools/sign-in", json!({"state": state, "code": "good"})).await.0, 400, "each attempt counts once");
    let state = start().await;
    assert_eq!(admin.send("POST", "tools/sign-in", json!({"state": state, "code": "good", "iss": "http://evil"})).await.0, 400);
    assert_eq!(wiki().await["signed_in"], false);
    let state = start().await;
    assert_eq!(admin.send("POST", "tools/sign-in", json!({"state": state, "code": "good"})).await.1["name"], "wiki");
    assert_eq!(wiki().await["tools"], json!([{"name": "mine"}]), "with a renewed token");
    let other = ask("/mcp/wiki", "tools/call", json!({"name": "mine"})).await;
    assert!(other["content"][0]["text"].as_str().unwrap().starts_with("Sign in to"), "{other}");
    // Whoever takes over the name does not get the sign-ins.
    assert_eq!(admin.send("PUT", "providers/wiki", json!({"settings": {"base_url": format!("{up}/mcp")}})).await.0, 200);
    assert!(wiki().await["problem"].as_str().unwrap().starts_with("Sign in to"));
    assert_eq!(admin.send("DELETE", "tools/wiki/sign-in", json!({})).await.0, 200);

    // Copies of requests go to storage.
    assert_eq!(admin.send("POST", "settings/archive/test", json!({})).await.0, 400, "it is not set up");
    let archive = json!({"url": format!("{up}/v1/bucket"), "access_key": "id", "secret_key": "not-for-anyone"});
    assert_eq!(admin.send("PUT", "settings/archive", archive).await.0, 200);
    assert!(!admin.get("settings").await.to_string().contains("not-for-anyone"));
    assert_eq!(admin.send("POST", "settings/archive/test", json!({})).await.0, 400, "the storage says no");
    let sent = g.seen().last().unwrap().clone();
    assert_eq!(sent.path, "/v1/bucket/test.txt");
    assert!(sent.headers["authorization"].to_str().unwrap().starts_with("AWS4-HMAC-SHA256 Credential=id/"));

    // Without a managing key, the API stays closed.
    let usage = json!({"name": "api", "arguments": {"method": "GET", "path": "/api/usage?by=api"}});
    assert_eq!(ask("/mcp/meterhouse", "tools/call", usage.clone()).await["isError"], true);
    let made = admin.send("POST", "keys", json!({"manages": true})).await.1;
    let key = made["key"].as_str().unwrap();
    let me = g.http.get(format!("{}/api/me", g.url)).bearer_auth(key).send().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(me["me"]["email"], "boss@example.com");
    let body = json!({"id": 1, "method": "tools/call", "params": usage});
    let reply = g.post("/mcp/meterhouse", body).bearer_auth(key).send().await.unwrap().text().await.unwrap();
    assert!(reply.contains(r#"\"name\":\"tools\""#), "{reply}");

    // The rest of a provider's API, unless it is a way around a rule.
    let get = async |path: &str| g.http.get(format!("{}/pass/{path}", g.url)).bearer_auth(&g.key).send().await.unwrap();
    assert_eq!(get("open/files").await.status(), 404);
    for name in ["open", "part", "guarded"] {
        let settings = json!({"template": "generic", "base_url": format!("{up}/open")});
        assert_eq!(add(name, settings).await.0, 200);
    }
    assert_eq!(get("open/files").await.status(), 403, "it is off");
    assert_eq!(add("open", json!({"pass": true})).await.0, 200);
    assert_eq!(add("part", json!({"pass": true})).await.0, 200);
    assert_eq!(add("guarded", json!({"pass": true})).await.0, 200);
    assert_eq!(get("open/files").await.json::<Value>().await.unwrap()["key"], "Bearer tool-secret");
    assert_eq!(get("part/files").await.status(), 403, "one of its models is blocked");
    assert_eq!(get("guarded/files").await.status(), 403, "a guardrail covers one of its models");
    // Written by hand, because clients tidy up dots in an address.
    let mut raw = tokio::net::TcpStream::connect(g.url.trim_start_matches("http://")).await.unwrap();
    let request = format!("GET /pass/open/x/../../../files HTTP/1.1\r\nhost: x\r\nconnection: close\r\nauthorization: Bearer {}\r\n\r\n", g.key);
    raw.write_all(request.as_bytes()).await.unwrap();
    let mut reply = String::new();
    raw.read_to_string(&mut reply).await.unwrap();
    assert!(reply.starts_with("HTTP/1.1 400"), "that is outside: {reply}");
    let paid = g.post("/pass/open/chat/completions", json!({})).bearer_auth(&g.key).send().await.unwrap();
    assert_eq!(paid.status(), 403, "nobody would know what it costs");

    // A company's sign-in service adds people and takes their access away.
    let scim = async |method: &str, path: &str, body: Value| {
        let request = g.http.request(method.parse().unwrap(), format!("{}/api/scim/v2/{path}", g.url)).bearer_auth(key);
        let r = request.header("content-type", "application/scim+json").body(body.to_string()).send().await.unwrap();
        (r.status().as_u16(), r.json::<Value>().await.unwrap_or_default())
    };
    let anna = scim("GET", "Users?filter=userName%20eq%20%22Anna@example.com%22", Value::Null).await.1["Resources"][0].clone();
    assert_eq!((&anna["userName"], &anna["active"]), (&json!("anna@example.com"), &json!(true)));
    let id = anna["id"].as_str().unwrap();
    assert_eq!(g.chat("priced/m", false).await.status(), 200);
    let off = json!({"Operations": [{"op": "Replace", "path": "active", "value": "False"}]});
    assert_eq!(scim("PATCH", &format!("Users/{id}"), off).await.1["active"], false);
    assert_eq!(g.chat("priced/m", false).await.status(), 401);
    assert_eq!(scim("PUT", &format!("Users/{id}"), json!({"userName": "anna@example.com", "active": true})).await.1["active"], true);
    assert_eq!(g.chat("priced/m", false).await.status(), 200);
    let mine = json!({"kind": "block", "models": ["priced/m"], "who": ["person:anna@example.com"]});
    assert_eq!(admin.send("POST", "rules", mine).await.0, 200);
    assert_eq!(scim("PUT", &format!("Users/{id}"), json!({"userName": "anna@new.example.com"})).await.0, 200);
    assert_eq!(g.chat("priced/m", false).await.status(), 403, "rules follow her to her new address");
    assert_eq!(scim("POST", "Users", json!({"userName": "new@example.com"})).await.0, 201);
    assert_eq!(scim("POST", "Users", json!({"userName": "new@example.com"})).await.0, 409);
    assert_eq!(scim("GET", "Users?count=1", Value::Null).await.1["totalResults"], 3);
    assert_eq!(scim("DELETE", "Users/999", Value::Null).await.0, 404);
}

#[tokio::test]
async fn speech_goes_both_ways_and_is_counted() {
    use futures_util::SinkExt;
    use tokio_tungstenite::{client_async, tungstenite::{Message, client::IntoClientRequest}};
    let rules = "[[rules]]\nkind = \"limit\"\nmeasure = \"requests\"\namount = 2\nper = \"day\"\nmodels = [\"voice/*\"]";
    let g = Gateway::with("realtime", rules).await;
    let text = std::fs::read_to_string(&g.config).unwrap();
    let voice = format!("[providers.voice]\ntemplate = \"generic\"\nbase_url = \"{}/voice\"\nkey_env = \"FAKE_KEY\"\nendpoints.realtime = \"/realtime\"\n", g.up);
    std::fs::write(&g.config, text.replace("[[rules]]", &format!("{voice}[[rules]]"))).unwrap();
    tokio::time::sleep(Duration::from_secs(6)).await;

    let address = g.url.trim_start_matches("http://");
    let connect = async |key: &str| {
        let mut request = format!("ws://{address}/v1/realtime?model=voice/live").into_client_request().unwrap();
        // The way browsers do it.
        request.headers_mut().insert("sec-websocket-protocol", format!("realtime, openai-insecure-api-key.{key}").parse().unwrap());
        client_async(request, tokio::net::TcpStream::connect(address).await.unwrap()).await
    };
    assert!(connect("mh-wrong").await.is_err());
    let (mut socket, _) = connect(&g.key).await.unwrap();
    let seen = g.seen().last().unwrap().clone();
    assert_eq!((seen.path.as_str(), &seen.headers["authorization"]), ("/voice/realtime?model=live", &"Bearer org-secret".parse().unwrap()));
    for last in [false, true] {
        socket.send(Message::text("hello")).await.unwrap();
        assert_eq!(socket.next().await.unwrap().unwrap(), Message::text("hello"));
        assert!(socket.next().await.unwrap().unwrap().to_string().contains("response.done"));
        if last {
            assert!(matches!(socket.next().await, Some(Ok(Message::Close(Some(frame)))) if frame.reason.contains("limit")));
        }
    }
    let used = &g.usage("model", 2).await[0];
    assert_eq!((used["input_tokens"].as_i64(), used["cache_read_tokens"].as_i64(), used["output_tokens"].as_i64()), (Some(40), Some(20), Some(40)));
    assert!(connect(&g.key).await.is_err(), "the limit holds for the next conversation too");
}
