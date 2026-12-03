//! HTTP routes, and who may call them.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use anyhow::Result;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, head, post},
};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

use crate::{
    catalog::ModelList,
    config::{Auth, Config, Files, Provider, Saved},
    console, proxy, settings,
    store::{Caller, KEY_PREFIX, Record, Store},
};

pub struct App {
    config: RwLock<Arc<Config>>,
    /// What `config` was made from.
    sources: tokio::sync::Mutex<(Files, Saved)>,
    pub config_changed: Notify,
    pub store: Store,
    pub records: mpsc::Sender<Record>,
    pub models: ModelList,
    pub http: reqwest::Client,
    /// Failed console sign-ins by email.
    pub failures: Mutex<HashMap<String, (u32, Instant)>>,
    /// Why a person's last provider sign-in from the console failed.
    pub sign_ins: Mutex<HashMap<(i64, String), String>>,
}

impl App {
    pub async fn new(files: Files, store: Store, records: mpsc::Sender<Record>) -> Result<Self> {
        let saved = settings::load(&store).await?;
        Ok(Self {
            config: RwLock::new(Arc::new(files.config(&saved)?)),
            sources: (files, saved).into(),
            config_changed: Notify::new(),
            store,
            records,
            models: ModelList::default(),
            http: http_client()?,
            failures: Mutex::default(),
            sign_ins: Mutex::default(),
        })
    }

    pub fn config(&self) -> Arc<Config> {
        self.config.read().unwrap().clone()
    }

    /// Applies changes to the settings files and to what the console saved.
    pub async fn reload(&self) -> Result<()> {
        let mut sources = self.sources.lock().await;
        let new = (Files::read(sources.0.path())?, settings::load(&self.store).await?);
        if new == *sources {
            return Ok(());
        }
        *sources = new;
        let config = sources.0.config(&sources.1)?;
        *self.config.write().unwrap() = Arc::new(config);
        self.config_changed.notify_one();
        tracing::info!("settings updated");
        Ok(())
    }

    /// Other instances and the command line also change settings, so this looks every few seconds.
    pub async fn reload_forever(&self) {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if let Err(error) = self.reload().await {
                tracing::error!(error = format!("{error:#}"), "still using the old settings");
            }
        }
    }

    pub async fn settings_path(&self) -> PathBuf {
        self.sources.lock().await.0.path().into()
    }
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
        post(move |State(app): State<Arc<App>>, only: Option<Path<String>>, headers: HeaderMap, body: Bytes| async move {
            // A separate task, so usage is still recorded when the client hangs up.
            match tokio::spawn(proxy::handle(app, api, only.map(|p| p.0), headers, body)).await {
                Ok(response) => response,
                Err(_) => error(api, StatusCode::INTERNAL_SERVER_ERROR, "Meterhouse failed on this request"),
            }
        })
    };
    let apis = Router::new()
        .route("/v1/chat/completions", api(Api::Chat))
        .route("/v1/messages", api(Api::Messages))
        .route("/v1/messages/count_tokens", api(Api::CountTokens))
        .route("/v1/responses", api(Api::Responses))
        .route("/v1/embeddings", api(Api::Embeddings))
        .route("/v1/models", get(models))
        // Claude Code checks this before its first request.
        .route("/api/hello", head(|| async {}));
    // Agents that use both protocols have one address for a provider. Only OpenAI's part of it ends in /v1.
    let without_v1 = Router::new()
        .route("/chat/completions", api(Api::Chat))
        .route("/responses", api(Api::Responses))
        .route("/embeddings", api(Api::Embeddings))
        .route("/models", get(models));
    apis.clone()
        // Each provider also has an address of its own, for coding agents that sign in to it themselves.
        .nest("/{provider}", apis.merge(without_v1))
        .route("/healthz", get(health))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .merge(console::router())
        .with_state(app)
}

async fn health(State(app): State<Arc<App>>) -> Response {
    match app.store.ping().await {
        true => "ok\n".into_response(),
        false => (StatusCode::SERVICE_UNAVAILABLE, "database unavailable\n").into_response(),
    }
}

async fn models(State(app): State<Arc<App>>, only: Option<Path<String>>, headers: HeaderMap) -> Response {
    if let Err((status, message)) = authenticate(&app, &headers).await {
        return error(Api::Chat, status, &message);
    }
    let ids = match only {
        None => model_names(&app),
        Some(Path(name)) => match provider(&app.config(), &name) {
            Ok(provider) => app.models.names(&name, provider),
            Err(message) => return error(Api::Chat, StatusCode::NOT_FOUND, &message),
        },
    };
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

/// Every name a request can ask for.
pub fn model_names(app: &App) -> Vec<String> {
    let config = app.config();
    let mut ids: Vec<String> = config.routes.keys().cloned().collect();
    for (name, provider) in config.providers.iter().filter(|(_, p)| p.problem().is_none()) {
        ids.extend(app.models.names(name, provider).iter().map(|m| format!("{name}/{m}")));
    }
    ids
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

/// What a coding agent signed in to this provider with. It is forwarded there, and never stored.
pub fn own_sign_in<'a>(provider: &Provider, has_own_address: bool, headers: &'a HeaderMap) -> Option<&'a str> {
    match provider.auth {
        Auth::ClaudeLogin => claude_login(headers),
        // Only the address says whose sign-in this is. Elsewhere it could belong to anyone.
        Auth::SignIn if has_own_address => [bearer(headers), header(headers, "x-api-key")]
            .into_iter()
            .flatten()
            .find(|t| !t.is_empty() && !t.starts_with(KEY_PREFIX) && !t.starts_with("sk-ant-")),
        _ => None,
    }
}

pub async fn authenticate(app: &App, headers: &HeaderMap) -> Result<Caller, (StatusCode, String)> {
    let key = header(headers, "x-meterhouse-key")
        .or_else(|| header(headers, "x-api-key").filter(|k| k.starts_with(KEY_PREFIX)))
        .or_else(|| bearer(headers).filter(|k| k.starts_with(KEY_PREFIX)));
    let Some(key) = key else {
        let hint = match claude_login(headers) {
            Some(_) => "Claude login received, but no Meterhouse key. Send your key in the x-meterhouse-key header",
            None if bearer(headers).is_some() => {
                "No Meterhouse key. If your app signs in to a provider itself, send your key in the x-meterhouse-key header"
            }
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

fn provider<'a>(config: &'a Config, name: &str) -> Result<&'a Provider, String> {
    let provider = config.providers.get(name).ok_or_else(|| format!("there is no provider named {name:?}"))?;
    match provider.problem() {
        None => Ok(provider),
        Some(problem) => Err(format!("provider {name} is not available: {problem}")),
    }
}

/// The `(provider, model)` pairs to try, in order.
pub fn resolve(
    app: &App,
    config: &Config,
    only: Option<&str>,
    model: &str,
    has_claude_login: bool,
) -> Result<Vec<(String, String)>, String> {
    let providers = &config.providers;
    let usable = |name: &str| provider(config, name).map(|_| ());
    if let Some(name) = only {
        usable(name)?;
        let model = model.strip_prefix(name).and_then(|m| m.strip_prefix('/')).unwrap_or(model);
        return Ok(vec![(name.into(), model.into())]);
    }
    if let Some(targets) = config.routes.get(model) {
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
    let by_prefix = |p: &Provider| p.model_prefixes.iter().any(|x| model.starts_with(x.as_str()));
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
