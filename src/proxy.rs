//! Forwards one request to a provider and records what it used.

use std::{
    convert::Infallible,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::Response,
};
use chrono::Utc;
use indexmap::IndexMap;
use serde_json::{Value, json, value::RawValue};
use tokio::{sync::mpsc, time::timeout};
use tokio_stream::{StreamExt, wrappers::ReceiverStream};

use crate::{
    config::{Auth, Provider},
    server::{Api, App, authenticate, claude_login, error, error_json, own_sign_in, resolve},
    sign_in, sse,
    store::{Outcome, Record},
    translate::{chat_to_messages, messages_to_chat},
    usage::Usage,
};

/// Top-level fields of a request. Values keep the exact text the client sent.
type Fields = IndexMap<String, Box<RawValue>>;

/// How the provider's protocol relates to the client's.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Native,
    /// Anthropic client, OpenAI provider.
    MessagesToChat,
    /// OpenAI client, Anthropic provider.
    ChatToMessages,
}

struct Plan {
    url: String,
    mode: Mode,
    body: Bytes,
    headers: HeaderMap,
    /// We asked for a usage report the client did not, so it must not see it.
    hide_usage: bool,
}

/// `only` is the provider whose own address the request came to.
pub async fn handle(app: Arc<App>, api: Api, only: Option<String>, headers: HeaderMap, body: Bytes) -> Response {
    let started = Instant::now();
    let caller = match authenticate(&app, &headers).await {
        Ok(caller) => caller,
        Err((status, message)) => return error(api, status, &message),
    };
    let Ok(fields) = serde_json::from_slice::<Fields>(&body) else {
        return error(api, StatusCode::BAD_REQUEST, "The request body is not a JSON object");
    };
    let field = |name: &str| fields.get(name).and_then(|v| serde_json::from_str::<Value>(v.get()).ok());
    let Some(Value::String(requested)) = field("model") else {
        return error(api, StatusCode::BAD_REQUEST, "model is missing");
    };
    let config = app.config();
    let targets = match resolve(&app, &config, only.as_deref(), &requested, claude_login(&headers).is_some()) {
        Ok(targets) => targets,
        Err(message) => return error(api, StatusCode::NOT_FOUND, &message),
    };

    let mut record = Record {
        started_at: Utc::now(),
        caller,
        tags: tags(&headers),
        api: api.name(),
        requested_model: requested.clone(),
        provider: String::new(),
        model: String::new(),
        billing: crate::config::Billing::Metered,
        streamed: field("stream") == Some(Value::Bool(true)),
        status: 0,
        outcome: Outcome::Error,
        error: None,
        attempts: 0,
        usage: Usage::default(),
        cost_nanousd: None,
        first_byte_ms: None,
        duration_ms: 0,
    };

    let last = targets.len() - 1;
    for (i, (name, model)) in targets.into_iter().enumerate() {
        let provider = &config.providers[&name];
        let token = match own_sign_in(provider, only.is_some(), &headers) {
            Some(own) => Ok(Token::Own(own.into())),
            None => sign_in::token(&app, record.caller.user_id, &name, provider).await.map(Token::Saved),
        };
        let plan = match token.and_then(|t| plan(provider, api, &model, &fields, &body, &headers, t)) {
            Ok(plan) => plan,
            Err(_) if i < last => continue,
            Err((status, message)) => return error(api, status, &message),
        };
        record.provider = name;
        record.model = model;
        record.billing = provider.billing;
        record.attempts += 1;

        let sent = app.http.post(&plan.url).headers(plan.headers.clone()).body(plan.body.clone()).send().await;
        let upstream = match sent {
            Ok(r) if i < last && matches!(r.status().as_u16(), 408 | 429 | 500 | 502 | 503 | 504 | 529) => {
                tracing::warn!(provider = record.provider, status = r.status().as_u16(), "trying the next provider");
                continue;
            }
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(provider = record.provider, error = %e.without_url(), "provider unreachable");
                if i < last {
                    continue;
                }
                let message = format!("{} could not be reached", record.provider);
                record.status = 502;
                record.error = Some("unreachable".into());
                finish(&app, record, api, started);
                return error(api, StatusCode::BAD_GATEWAY, &message);
            }
        };
        record.status = upstream.status().as_u16();
        let is_stream = upstream
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"text/event-stream"));
        let reply = reply(&upstream, &record);
        return match is_stream && upstream.status().is_success() {
            true => {
                let client_usage = field("stream_options").is_some_and(|o| o["include_usage"] == true);
                stream(app, api, plan, upstream, reply, record, client_usage, started)
            }
            false => whole(&app, api, plan.mode, upstream, reply, record, started).await,
        };
    }
    unreachable!("the last target always returns")
}

fn tags(headers: &HeaderMap) -> Vec<String> {
    let raw = headers.get("x-meterhouse-tags").and_then(|v| v.to_str().ok()).unwrap_or_default();
    let mut tags: Vec<String> =
        raw.split(',').map(|t| t.trim().chars().take(64).collect::<String>()).filter(|t| !t.is_empty()).collect();
    tags.sort();
    tags.dedup();
    tags.truncate(20);
    tags
}

type Refusal = (StatusCode, String);

/// A person's sign-in to a provider.
enum Token {
    /// Sent by their coding agent.
    Own(String),
    /// Made with `meterhouse login`, if the provider takes those.
    Saved(Option<String>),
}

fn plan(
    provider: &Provider,
    api: Api,
    model: &str,
    fields: &Fields,
    original: &Bytes,
    client: &HeaderMap,
    token: Token,
) -> Result<Plan, Refusal> {
    let e = &provider.endpoints;
    let native = match api {
        Api::Chat => &e.chat,
        Api::Messages => &e.messages,
        Api::Responses => &e.responses,
        Api::Embeddings => &e.embeddings,
        Api::CountTokens => &e.count_tokens,
    };
    let (path, mode) = match (native, api) {
        (Some(path), _) => (path, Mode::Native),
        (None, Api::Messages) if e.chat.is_some() => (e.chat.as_ref().unwrap(), Mode::MessagesToChat),
        (None, Api::Chat) if e.messages.is_some() => (e.messages.as_ref().unwrap(), Mode::ChatToMessages),
        _ => {
            let message = format!("{} does not support the {} API", provider.title, api.name());
            return Err((StatusCode::NOT_FOUND, message));
        }
    };

    let mut hide_usage = false;
    let body = if mode == Mode::Native {
        let mut changed = Fields::new();
        let raw = |v: &Value| serde_json::value::to_raw_value(v).expect("a JSON value is valid JSON");
        let model = raw(&model.into());
        if fields["model"].get() != model.get() {
            changed.insert("model".into(), model);
        }
        if api == Api::Chat && fields.get("stream").is_some_and(|s| s.get() == "true") {
            let options = fields.get("stream_options").and_then(|o| serde_json::from_str(o.get()).ok());
            let mut options = options.filter(Value::is_object).unwrap_or(json!({}));
            if options["include_usage"] != true {
                options["include_usage"] = true.into();
                changed.insert("stream_options".into(), raw(&options));
                hide_usage = true;
            }
        }
        if changed.is_empty() {
            original.clone()
        } else {
            let mut fields = fields.clone();
            fields.extend(changed);
            serde_json::to_vec(&fields).expect("raw fields are valid JSON").into()
        }
    } else {
        let body: Value = serde_json::from_slice(original).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        let translated = match mode {
            Mode::MessagesToChat => messages_to_chat::request(&body, model, provider),
            _ => chat_to_messages::request(&body, model, provider),
        };
        translated.map_err(|m| (StatusCode::BAD_REQUEST, m))?.to_string().into()
    };
    let to_anthropic = api.is_anthropic() && mode == Mode::Native || mode == Mode::ChatToMessages;
    let headers = headers(provider, to_anthropic, client, token)?;
    Ok(Plan { url: provider.url(path), mode, body, headers, hide_usage })
}

/// Builds the provider's headers from nothing, so no client credential gets through by accident.
fn headers(
    provider: &Provider,
    to_anthropic: bool,
    client: &HeaderMap,
    token: Token,
) -> Result<HeaderMap, Refusal> {
    let mut out = HeaderMap::new();
    if let Token::Own(_) = token {
        // The provider expects the coding agent's own request, so everything else it sent goes along too.
        const PRIVATE: [&str; 11] = [
            "host", "connection", "content-length", "transfer-encoding", "accept-encoding", "cookie", "x-api-key",
            "forwarded", "x-real-ip", "te", "upgrade",
        ];
        for (name, value) in client {
            let n = name.as_str();
            if !PRIVATE.contains(&n) && !n.starts_with("x-meterhouse-") && !n.starts_with("x-forwarded-") {
                out.append(name, value.clone());
            }
        }
        out.remove(header::AUTHORIZATION);
    } else {
        out.insert(header::USER_AGENT, HeaderValue::from_static(concat!("meterhouse/", env!("CARGO_PKG_VERSION"))));
        for (name, value) in client {
            let n = name.as_str();
            let wanted = n == "accept" || to_anthropic && n.starts_with("anthropic-");
            if wanted || provider.forward_headers.iter().any(|f| f == n) {
                out.insert(name, value.clone());
            }
        }
    }
    out.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if to_anthropic && !out.contains_key("anthropic-version") {
        out.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
    }

    let missing = |message: &str| (StatusCode::UNAUTHORIZED, message.to_string());
    let key = || provider.key.clone().unwrap_or_default();
    let (name, secret) = match (provider.auth, token) {
        (_, Token::Own(token) | Token::Saved(Some(token))) => (header::AUTHORIZATION, format!("Bearer {token}")),
        (Auth::None, _) => return Ok(out),
        (Auth::Bearer, _) => (header::AUTHORIZATION, format!("Bearer {}", key())),
        (Auth::XApiKey, _) => (HeaderName::from_static("x-api-key"), key()),
        (Auth::SignIn | Auth::ClaudeLogin, _) => {
            return Err(missing("Sign in to your coding agent with your own subscription to use this provider"));
        }
    };
    let mut value = HeaderValue::from_str(&secret).map_err(|_| missing("The provider key contains invalid characters"))?;
    value.set_sensitive(true);
    out.insert(name, value);
    Ok(out)
}

/// Starts the client's response with the provider headers that clients rely on.
fn reply(upstream: &reqwest::Response, record: &Record) -> axum::http::response::Builder {
    let mut reply = Response::builder().status(upstream.status());
    for (name, value) in upstream.headers() {
        let n = name.as_str();
        let wanted = ["retry-after", "x-should-retry", "request-id", "x-request-id"].contains(&n)
            || n.starts_with("anthropic-")
            || n.starts_with("x-ratelimit-");
        if wanted {
            reply = reply.header(name, value);
        }
    }
    match HeaderValue::from_str(&format!("{}/{}", record.provider, record.model)) {
        Ok(served_by) => reply.header("x-meterhouse-served-by", served_by),
        Err(_) => reply,
    }
}

async fn whole(
    app: &App,
    api: Api,
    mode: Mode,
    upstream: reqwest::Response,
    reply: axum::http::response::Builder,
    mut record: Record,
    started: Instant,
) -> Response {
    let status = upstream.status();
    let content_type = upstream.headers().get(header::CONTENT_TYPE).cloned();
    let body = match upstream.bytes().await {
        Ok(body) => body,
        Err(_) => {
            record.status = 502;
            record.error = Some("connection lost".into());
            let message = format!("{} stopped before finishing its answer", record.provider);
            finish(app, record, api, started);
            return error(api, StatusCode::BAD_GATEWAY, &message);
        }
    };
    let json: Value = serde_json::from_slice(&body).unwrap_or_default();
    if let Some(usage) = json.get("usage").filter(|u| u.is_object()) {
        record.usage.read(usage);
    }
    let failed = !status.is_success();
    if failed {
        record.error = Some(error_kind(&json));
    } else {
        record.outcome = Outcome::Ok;
    }
    let body = match mode {
        Mode::Native => body,
        _ if failed => {
            let message = json.pointer("/error/message").or(json.get("message")).and_then(Value::as_str);
            finish(app, record, api, started);
            return error(api, status, message.unwrap_or("The provider rejected this request"));
        }
        Mode::MessagesToChat => {
            messages_to_chat::response(&json, &record.requested_model, &record.usage).to_string().into()
        }
        Mode::ChatToMessages => {
            chat_to_messages::response(&json, &record.requested_model, &record.usage).to_string().into()
        }
    };
    finish(app, record, api, started);
    let content_type = content_type.unwrap_or(HeaderValue::from_static("application/json"));
    reply.header(header::CONTENT_TYPE, content_type).body(Body::from(body)).expect("headers were already valid")
}

/// The provider's error code. Its message is left out because it can quote the prompt.
fn error_kind(json: &Value) -> String {
    let code = ["/error/type", "/error/code"].iter().find_map(|p| json.pointer(p)?.as_str());
    code.unwrap_or("error").chars().take(80).collect()
}

/// Follows a stream in the provider's own protocol.
struct Watch {
    api: Api,
    usage: Usage,
    /// The answer is complete, though the usage report may still follow.
    answered: bool,
    /// Nothing more will come.
    done: bool,
    error: Option<String>,
}

impl Watch {
    fn see(&mut self, data: &str, event: &Value) {
        if data == "[DONE]" {
            self.done = true;
        }
        let kind = event["type"].as_str().unwrap_or_default();
        if event["error"].is_object() {
            self.error = Some(error_kind(event));
        }
        let usage = match (self.api, kind) {
            (Api::Messages, "message_start") => &event["message"]["usage"],
            (Api::Messages, "message_delta") => {
                self.answered = true;
                &event["usage"]
            }
            (Api::Messages, "message_stop") => {
                self.done = true;
                return;
            }
            (Api::Responses, "response.completed" | "response.incomplete" | "response.failed") => {
                self.answered = true;
                self.done = true;
                if kind == "response.failed" {
                    self.error = Some(error_kind(&event["response"]));
                }
                &event["response"]["usage"]
            }
            (Api::Chat, _) => {
                self.answered |= event["choices"][0]["finish_reason"].is_string();
                &event["usage"]
            }
            _ => return,
        };
        if usage.is_object() {
            self.usage.read(usage);
        }
    }
}

enum Output {
    Native { hide_usage: bool },
    Anthropic(messages_to_chat::Stream),
    OpenAi(chat_to_messages::Stream, bool),
}

fn anthropic_event(v: &Value) -> Bytes {
    format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap_or_default()).into()
}

fn openai_event(v: &Value) -> Bytes {
    format!("data: {v}\n\n").into()
}

impl Output {
    fn event(&mut self, event: &sse::Event, json: &Value) -> Vec<Bytes> {
        match self {
            Output::Native { hide_usage } => {
                let usage_only = json["usage"].is_object() && json["choices"].as_array().is_some_and(Vec::is_empty);
                match *hide_usage && usage_only {
                    true => vec![],
                    false => vec![event.raw.clone()],
                }
            }
            Output::Anthropic(s) => s.feed(json).iter().map(anthropic_event).collect(),
            Output::OpenAi(s, _) => s.feed(json).iter().map(openai_event).collect(),
        }
    }

    /// What the client still needs after the provider's last event.
    fn end(&mut self, usage: &Usage) -> Vec<Bytes> {
        const CUT: &str = "The provider stopped before finishing its answer";
        match self {
            Output::Native { .. } => vec![],
            Output::Anthropic(s) => match s.finish(usage) {
                Some(events) => events.iter().map(anthropic_event).collect(),
                None => vec![anthropic_event(&error_json(Api::Messages, "api_error", CUT))],
            },
            Output::OpenAi(s, include_usage) => match s.finish(usage, *include_usage) {
                Some(chunks) => {
                    chunks.iter().map(openai_event).chain([Bytes::from_static(b"data: [DONE]\n\n")]).collect()
                }
                None => vec![openai_event(&error_json(Api::Chat, "api_error", CUT))],
            },
        }
    }

    fn keep_alive(&self) -> Option<Bytes> {
        match self {
            Output::Native { .. } => None,
            Output::Anthropic(_) => Some(anthropic_event(&json!({"type": "ping"}))),
            Output::OpenAi(..) => Some(Bytes::from_static(b": waiting\n\n")),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn stream(
    app: Arc<App>,
    api: Api,
    plan: Plan,
    mut upstream: reqwest::Response,
    reply: axum::http::response::Builder,
    mut record: Record,
    client_usage: bool,
    started: Instant,
) -> Response {
    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let provider_api = match plan.mode {
        Mode::Native => api,
        Mode::MessagesToChat => Api::Chat,
        Mode::ChatToMessages => Api::Messages,
    };
    let mut output = match plan.mode {
        Mode::Native => Output::Native { hide_usage: plan.hide_usage },
        Mode::MessagesToChat => Output::Anthropic(Default::default()),
        Mode::ChatToMessages => Output::OpenAi(chat_to_messages::Stream::new(&record.requested_model), client_usage),
    };
    let mut watch = Watch { api: provider_api, usage: Usage::default(), answered: false, done: false, error: None };

    tokio::spawn(async move {
        let mut parser = sse::Parser::default();
        if let Output::Anthropic(s) = &output {
            let _ = tx.send(anthropic_event(&s.start(&record.requested_model))).await;
        }
        loop {
            let next = tokio::select! {
                // Once the answer is complete, stay for the usage report even if the client has left.
                _ = tx.closed(), if !watch.answered => break,
                next = timeout(Duration::from_secs(10), upstream.chunk()) => next,
            };
            let events = match next {
                Err(_) if tx.is_closed() => break,
                Err(_) => {
                    if let Some(ping) = output.keep_alive() {
                        let _ = tx.send(ping).await;
                    }
                    continue;
                }
                Ok(Err(_)) => {
                    watch.error.get_or_insert("connection lost".into());
                    break;
                }
                Ok(Ok(Some(chunk))) => parser.feed(&chunk),
                Ok(Ok(None)) => {
                    if let Some(event) = parser.finish() {
                        let json = serde_json::from_str(&event.data).unwrap_or_default();
                        watch.see(&event.data, &json);
                        for bytes in output.event(&event, &json) {
                            let _ = tx.send(bytes).await;
                        }
                    }
                    break;
                }
            };
            for event in events {
                record.first_byte_ms.get_or_insert_with(|| started.elapsed().as_millis() as i32);
                let json: Value = serde_json::from_str(&event.data).unwrap_or_default();
                watch.see(&event.data, &json);
                for bytes in output.event(&event, &json) {
                    let _ = tx.send(bytes).await;
                }
            }
            if watch.done && plan.mode != Mode::Native {
                break;
            }
        }

        let complete = watch.answered || watch.done;
        record.outcome = match (&watch.error, complete) {
            (Some(_), _) => Outcome::Error,
            (None, true) => Outcome::Ok,
            (None, false) if tx.is_closed() => Outcome::Cancelled,
            (None, false) => {
                watch.error = Some("ended early".into());
                Outcome::Error
            }
        };
        for bytes in output.end(&watch.usage) {
            let _ = tx.send(bytes).await;
        }
        record.error = watch.error;
        record.usage = watch.usage;
        finish(&app, record, api, started);
    });

    let body = Body::from_stream(ReceiverStream::new(rx).map(Ok::<_, Infallible>));
    reply
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        // Keeps nginx from holding the stream back.
        .header("x-accel-buffering", "no")
        .body(body)
        .expect("headers were already valid")
}

fn finish(app: &App, mut record: Record, api: Api, started: Instant) {
    record.duration_ms = started.elapsed().as_millis() as i32;
    let config = app.config();
    // The provider can be removed while it is still answering.
    let reports_cost = config.providers.get(&record.provider).is_some_and(|p| p.reports_cost);
    record.cost_nanousd = match record.usage.reported_cost.filter(|_| reports_cost) {
        Some(dollars) => Some((dollars * 1e9).round() as i64),
        None => app
            .models
            .price(&config, &record.provider, &record.model)
            .and_then(|price| record.usage.cost(&price)),
    };
    tracing::info!(
        provider = record.provider, model = record.model, status = record.status, outcome = ?record.outcome,
        input = record.usage.input, output = record.usage.output, ms = record.duration_ms, "request"
    );
    // Counting tokens is free and has no usage of its own.
    if api == Api::CountTokens {
        return;
    }
    if let Err(error) = app.records.try_send(record) {
        tracing::error!(%error, "usage record lost");
    }
}
