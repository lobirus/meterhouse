//! Voice and other conversations over a WebSocket, as in OpenAI's Realtime API.

use std::{sync::Arc, time::Instant};

use axum::{
    extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, header},
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message as Theirs, handshake::client::generate_key, protocol::Role},
};

use crate::{
    config::Config,
    proxy::{Call, Token, new_record, secrets},
    routing::{Target, resolve},
    rules::{self, Rule, Ticket, What},
    server::{Api, App, authenticate, error},
    store::{Caller, Outcome},
    shape::Shape,
};

/// Browsers cannot send headers, so the key comes as the name of a protocol.
const KEY: &str = "openai-insecure-api-key.";

pub async fn handle(app: Arc<App>, only: Option<String>, model: String, mut headers: HeaderMap, socket: WebSocketUpgrade) -> Response {
    let refuse = |status, message: &str| error(Api::Realtime, status, message);
    let protocols = headers.get(header::SEC_WEBSOCKET_PROTOCOL).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if let Some(key) = protocols.split(',').find_map(|p| p.trim().strip_prefix(KEY)).and_then(|key| key.parse().ok()) {
        headers.insert("x-meterhouse-key", key);
    }
    let caller = match authenticate(&app, &headers).await {
        Ok(caller) => caller,
        Err((status, message)) => return refuse(status, &message),
    };
    let config = app.config();
    let mut targets = match resolve(&app, &config, only.as_deref(), &model, false, None, &Shape::default()) {
        Ok(targets) => targets,
        Err(message) => return refuse(StatusCode::NOT_FOUND, &message),
    };
    targets.retain(|t| config.providers[&t.0].endpoints.contains_key(&Api::Realtime));
    let Some(target) = targets.first().cloned() else {
        return refuse(StatusCode::NOT_FOUND, &format!("{model} has no realtime API"));
    };
    let rules: Vec<&Rule> = config.rules.iter().filter(|r| r.is_for(&caller)).collect();
    if !rules::allowed(&rules, &model, &target) {
        return refuse(StatusCode::FORBIDDEN, &format!("You may not use {model}. Ask an administrator for access"));
    }
    if rules.iter().any(|r| matches!(r.what, What::Guard(_)) && r.covers(&model, &target)) {
        return refuse(StatusCode::FORBIDDEN, "A guardrail applies to you, and it cannot check speech");
    }
    if let Err((status, message)) = limits(&app, &config, &rules, &caller, &model, &target).await {
        return refuse(status, &message);
    }
    let provider = match connect(&app, &config, &caller, &target).await {
        Ok(provider) => provider,
        Err((status, message)) => return refuse(status, &message),
    };
    let running = Some(app.meters.start(&rules, &caller, &model, &target));
    socket.protocols(["realtime"]).on_upgrade(async move |client| Talk { app, caller, headers, model, target, running }.run(client, provider).await)
}

type Provider = WebSocketStream<reqwest::Upgraded>;
type Refusal = (StatusCode, String);

async fn limits(app: &App, config: &Config, rules: &[&Rule], caller: &Caller, model: &str, target: &Target) -> Result<(), Refusal> {
    match app.meters.check(&app.store.pool, &config.time_zone, rules, caller, model, target).await {
        Ok(None) => Ok(()),
        Ok(Some(reached)) => Err((StatusCode::TOO_MANY_REQUESTS, reached.message)),
        Err(_) => Err((StatusCode::SERVICE_UNAVAILABLE, "Meterhouse cannot reach its database".into())),
    }
}

async fn connect(app: &App, config: &Config, caller: &Caller, target: &Target) -> Result<Provider, Refusal> {
    let provider = &config.providers[&target.0];
    let key = secrets(provider, Token::Saved(None))?;
    let mut url = reqwest::Url::parse(&provider.url(&provider.endpoints[&Api::Realtime])).map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    url.query_pairs_mut().append_pair("model", &target.1);
    let mut request = app.sockets.get(url).header(header::CONNECTION, "Upgrade").header(header::UPGRADE, "websocket");
    request = request.header(header::SEC_WEBSOCKET_VERSION, "13").header(header::SEC_WEBSOCKET_KEY, generate_key());
    if let Some((name, keys)) = key {
        request = request.header(name, keys[caller.user_id as usize % keys.len()].clone());
    }
    let lost = |_| (StatusCode::BAD_GATEWAY, format!("{} could not be reached", target.0));
    let reply = request.send().await.map_err(lost)?;
    if reply.status() != StatusCode::SWITCHING_PROTOCOLS {
        let status = reply.status();
        let body: Value = reply.json().await.unwrap_or_default();
        return Err((status, body["error"]["message"].as_str().unwrap_or("The provider refused the connection").into()));
    }
    Ok(WebSocketStream::from_raw_socket(reply.upgrade().await.map_err(lost)?, Role::Client, None).await)
}

struct Talk {
    app: Arc<App>,
    caller: Caller,
    headers: HeaderMap,
    model: String,
    target: Target,
    running: Option<Ticket>,
}

impl Talk {
    /// Passes messages on in both directions until either side is done.
    async fn run(mut self, mut client: WebSocket, mut provider: Provider) {
        let mut asked = Instant::now();
        loop {
            let done = tokio::select! {
                message = client.recv() => match message {
                    Some(Ok(Message::Text(text))) => provider.send(Theirs::text(text.as_str())).await.is_err(),
                    Some(Ok(Message::Binary(data))) => provider.send(Theirs::Binary(data)).await.is_err(),
                    Some(Ok(Message::Close(_)) | Err(_)) | None => true,
                    // Both libraries answer these themselves.
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => false,
                },
                message = provider.next() => match message {
                    Some(Ok(Theirs::Text(text))) => {
                        let reached = self.see(text.as_str(), &mut asked).await;
                        let lost = client.send(Message::Text(text.as_str().into())).await.is_err();
                        if let Some(message) = &reached {
                            // A close reason has at most 123 bytes.
                            let reason = message.chars().take(120).filter(char::is_ascii).collect::<String>();
                            let _ = client.send(Message::Close(Some(CloseFrame { code: 1008, reason: reason.into() }))).await;
                        }
                        lost || reached.is_some()
                    }
                    Some(Ok(Theirs::Binary(data))) => client.send(Message::Binary(data)).await.is_err(),
                    Some(Ok(Theirs::Close(frame))) => {
                        let frame = frame.map(|f| CloseFrame { code: f.code.into(), reason: f.reason.as_str().into() });
                        let _ = client.send(Message::Close(frame)).await;
                        true
                    }
                    Some(Err(_)) | None => true,
                    Some(Ok(_)) => false,
                },
            };
            if done {
                break;
            }
        }
        let _ = provider.close(None).await;
    }

    /// Records every answer. Returns why the conversation has to end, if it does.
    async fn see(&mut self, text: &str, asked: &mut Instant) -> Option<String> {
        // Most messages are sound, and large.
        if text.contains("\"response.created\"") {
            *asked = Instant::now();
        }
        if !text.contains("\"response.done\"") {
            return None;
        }
        let event: Value = serde_json::from_str(text).ok().filter(|e: &Value| e["type"] == "response.done")?;
        let config = self.app.config();
        let billing = config.providers.get(&self.target.0)?.billing;
        let mut record = new_record(self.caller.clone(), Api::Realtime, &self.headers, &self.model, self.target.clone(), billing);
        record.usage.read(&event["response"]["usage"]);
        let failed = event["response"]["status"] == "failed";
        (record.status, record.attempts, record.streamed) = (200, 1, true);
        record.outcome = if failed { Outcome::Error } else { Outcome::Ok };
        record.error = failed.then(|| "failed".into());
        let mut call = Call::new(self.app.clone(), Api::Realtime, record);
        call.started = *asked;
        call.finish(Default::default(), Default::default());
        let rules: Vec<&Rule> = config.rules.iter().filter(|r| r.is_for(&self.caller)).collect();
        // This conversation must not stand in its own way.
        self.running = None;
        let reached = limits(&self.app, &config, &rules, &self.caller, &self.model, &self.target).await.err();
        self.running = Some(self.app.meters.start(&rules, &self.caller, &self.model, &self.target));
        reached.map(|(_, message)| message)
    }
}
