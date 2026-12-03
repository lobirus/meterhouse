//! HTTP routes, and who may call them.

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, head, post},
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{
    catalog::ModelList,
    config::{Auth, Config},
    proxy,
    store::{Caller, KEY_PREFIX, Record, Store},
};

pub struct App {
    pub config: Config,
    pub store: Store,
    pub records: mpsc::Sender<Record>,
    pub models: ModelList,
    pub http: reqwest::Client,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    Chat,
    Messages,
    Responses,
    Embeddings,
    CountTokens,
}

impl Api {
    pub fn name(self) -> &'static str {
        match self {
            Api::Chat => "chat",
            Api::Messages => "messages",
            Api::Responses => "responses",
            Api::Embeddings => "embeddings",
            Api::CountTokens => "count_tokens",
        }
    }

    pub fn is_anthropic(self) -> bool {
        matches!(self, Api::Messages | Api::CountTokens)
    }
}

pub fn http_client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(600))
        // A redirect could carry a credential to another host.
        .redirect(reqwest::redirect::Policy::none())
        .build()
}

pub fn router(app: Arc<App>) -> Router {
    let api = |api: Api| {
        post(move |State(app): State<Arc<App>>, headers: HeaderMap, body: Bytes| async move {
            // A separate task, so usage is still recorded when the client hangs up.
            match tokio::spawn(proxy::handle(app, api, headers, body)).await {
                Ok(response) => response,
                Err(_) => error(api, StatusCode::INTERNAL_SERVER_ERROR, "Meterhouse failed on this request"),
            }
        })
    };
    Router::new()
        .route("/v1/chat/completions", api(Api::Chat))
        .route("/v1/messages", api(Api::Messages))
        .route("/v1/messages/count_tokens", api(Api::CountTokens))
        .route("/v1/responses", api(Api::Responses))
        .route("/v1/embeddings", api(Api::Embeddings))
        .route("/v1/models", get(models))
        .route("/healthz", get(health))
        // Claude Code checks this before its first request.
        .route("/api/hello", head(|| async {}))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(app)
}

async fn health(State(app): State<Arc<App>>) -> Response {
    match app.store.ping().await {
        true => "ok\n".into_response(),
        false => (StatusCode::SERVICE_UNAVAILABLE, "database unavailable\n").into_response(),
    }
}

async fn models(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    if let Err((status, message)) = authenticate(&app, &headers).await {
        return error(Api::Chat, status, &message);
    }
    let mut ids: Vec<String> = app.config.routes.keys().cloned().collect();
    for (name, provider) in app.config.providers.iter().filter(|(_, p)| p.problem().is_none()) {
        ids.extend(app.models.names(name, provider).iter().map(|m| format!("{name}/{m}")));
    }
    // One answer that both OpenAI and Anthropic clients can read.
    let data: Vec<Value> = ids
        .iter()
        .map(|id| {
            json!({"id": id, "object": "model", "type": "model", "display_name": id, "owned_by": "meterhouse",
                   "created": 0, "created_at": "1970-01-01T00:00:00Z"})
        })
        .collect();
    Json(json!({"object": "list", "data": data, "has_more": false,
                "first_id": ids.first(), "last_id": ids.last()}))
    .into_response()
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok().map(str::trim)
}

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    header(headers, header::AUTHORIZATION.as_str())?.strip_prefix("Bearer ").map(str::trim)
}

/// The login Claude Code sends when a person is signed in with their own subscription.
pub fn claude_login(headers: &HeaderMap) -> Option<&str> {
    bearer(headers).filter(|t| t.starts_with("sk-ant-oat"))
}

pub async fn authenticate(app: &App, headers: &HeaderMap) -> Result<Caller, (StatusCode, String)> {
    let key = header(headers, "x-meterhouse-key")
        .or_else(|| header(headers, "x-api-key").filter(|k| k.starts_with(KEY_PREFIX)))
        .or_else(|| bearer(headers).filter(|k| k.starts_with(KEY_PREFIX)));
    let Some(key) = key else {
        let hint = match claude_login(headers) {
            Some(_) => "Claude login received, but no Meterhouse key. Send your key in the x-meterhouse-key header",
            None => "Missing Meterhouse key",
        };
        return Err((StatusCode::UNAUTHORIZED, hint.into()));
    };
    match app.store.caller(key).await {
        Ok(Some(caller)) => Ok(caller),
        Ok(None) => Err((StatusCode::UNAUTHORIZED, "Unknown or revoked Meterhouse key".into())),
        Err(error) => {
            tracing::error!(%error, "cannot check a key");
            Err((StatusCode::SERVICE_UNAVAILABLE, "Meterhouse cannot reach its database".into()))
        }
    }
}

/// The `(provider, model)` pairs to try, in order.
pub fn resolve(app: &App, model: &str, has_claude_login: bool) -> Result<Vec<(String, String)>, String> {
    let providers = &app.config.providers;
    let usable = |name: &str| match providers[name].problem() {
        None => Ok(()),
        Some(problem) => Err(format!("provider {name} is not available: {problem}")),
    };
    if let Some(targets) = app.config.routes.get(model) {
        let all: Vec<(String, String)> =
            targets.iter().filter_map(|t| t.split_once('/')).map(|(p, m)| (p.into(), m.into())).collect();
        let ready: Vec<_> = all.iter().filter(|(p, _)| usable(p).is_ok()).cloned().collect();
        return match ready.is_empty() {
            true => Err(usable(&all[0].0).unwrap_err()),
            false => Ok(ready),
        };
    }
    if let Some((name, rest)) = model.split_once('/').filter(|(p, _)| providers.contains_key(*p)) {
        usable(name)?;
        return Ok(vec![(name.into(), rest.into())]);
    }

    // A bare model name: whoever lists it, or else whoever its prefix belongs to.
    let ready: HashMap<&String, _> = providers
        .iter()
        .filter(|(_, p)| p.problem().is_none() && (p.auth == Auth::ClaudeLogin) <= has_claude_login)
        .collect();
    let by_prefix = |p: &crate::config::Provider| p.model_prefixes.iter().any(|x| model.starts_with(x.as_str()));
    if let Some((name, _)) = ready.iter().find(|(_, p)| p.auth == Auth::ClaudeLogin && by_prefix(p)) {
        return Ok(vec![(name.to_string(), model.into())]);
    }
    let mut found: Vec<&String> =
        ready.iter().filter(|(name, p)| app.models.has(name, p, model)).map(|(name, _)| *name).collect();
    if found.is_empty() {
        found = ready.iter().filter(|(_, p)| by_prefix(p)).map(|(name, _)| *name).collect();
    }
    found.sort();
    match found.as_slice() {
        [] => Err(format!("no available provider has a model named {model:?}")),
        [name] => Ok(vec![(name.to_string(), model.into())]),
        // Picking one silently could cost more than the caller expects.
        many => {
            let options: Vec<String> = many.iter().map(|name| format!("{name}/{model}")).collect();
            Err(format!("several providers have {model:?}. Use one of: {}", options.join(", ")))
        }
    }
}

/// An error in the shape the client's protocol expects.
pub fn error(api: Api, status: StatusCode, message: &str) -> Response {
    let kind = match status.as_u16() {
        400 | 413 | 422 => "invalid_request_error",
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        429 => "rate_limit_error",
        529 => "overloaded_error",
        _ => "api_error",
    };
    (status, Json(error_json(api, kind, message))).into_response()
}

pub fn error_json(api: Api, kind: &str, message: &str) -> Value {
    match api.is_anthropic() {
        true => json!({"type": "error", "error": {"type": kind, "message": message}}),
        false => json!({"error": {"type": kind, "message": message, "param": null, "code": null}}),
    }
}
