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
    extract::{DefaultBodyLimit, Path, Query, State, ws::WebSocketUpgrade},
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{any, get, head, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};

use crate::{
    cache::Cache,
    catalog::ModelList,
    config::{Auth, Config, Files, Provider, Saved},
    console, mcp, proxy, realtime,
    routing::{Health, provider},
    rules::Meters,
    settings,
    store::{Caller, KEY_PREFIX, Record, Store},
    telemetry::Telemetry,
};

pub struct App {
    config: RwLock<Arc<Config>>,
    /// What `config` was made from.
    sources: tokio::sync::Mutex<(Files, Saved)>,
    pub config_changed: Notify,
    pub store: Store,
    pub records: mpsc::Sender<Record>,
    pub models: ModelList,
    pub health: Health,
    pub meters: Arc<Meters>,
    pub cache: Cache,
    /// A newer version of Meterhouse, if there is one.
    pub update: Mutex<Option<String>>,
    pub sessions: mcp::Sessions,
    pub telemetry: Telemetry,
    pub http: reqwest::Client,
    /// For WebSockets, which need the older protocol.
    pub sockets: reqwest::Client,
    /// Failed console sign-ins by email.
    pub failures: Mutex<HashMap<String, (u32, Instant)>>,
    /// Why a person's last provider sign-in from the console failed.
    pub sign_ins: Mutex<HashMap<(i64, String), String>>,
}

impl App {
    pub async fn new(files: Files, store: Store, records: mpsc::Sender<Record>, telemetry: Telemetry) -> Result<Self> {
        let saved = settings::load(&store).await?;
        Ok(Self {
            config: RwLock::new(Arc::new(files.config(&saved)?)),
            sources: (files, saved).into(),
            config_changed: Notify::new(),
            store,
            records,
            models: ModelList::default(),
            health: Health::default(),
            meters: Arc::default(),
            cache: Cache::default(),
            update: Mutex::default(),
            sessions: Default::default(),
            telemetry,
            http: http_client()?,
            sockets: reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).http1_only().build()?,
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
        let new = (Files::read(sources.0.path()).await?, settings::load(&self.store).await?);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Api {
    Chat,
    Messages,
    Responses,
    Embeddings,
    CountTokens,
    Completions,
    Moderations,
    Images,
    ImageEdits,
    Speech,
    Transcriptions,
    Translations,
    Rerank,
    Realtime,
    /// Tools of MCP servers.
    Tools,
    /// Anything else a provider offers, passed on as it is.
    Other,
}

/// Where clients find each one, after `/v1`.
const PATHS: [(&str, Api); 13] = [
    ("/chat/completions", Api::Chat),
    ("/messages", Api::Messages),
    ("/messages/count_tokens", Api::CountTokens),
    ("/responses", Api::Responses),
    ("/embeddings", Api::Embeddings),
    ("/completions", Api::Completions),
    ("/moderations", Api::Moderations),
    ("/images/generations", Api::Images),
    ("/images/edits", Api::ImageEdits),
    ("/audio/speech", Api::Speech),
    ("/audio/transcriptions", Api::Transcriptions),
    ("/audio/translations", Api::Translations),
    ("/rerank", Api::Rerank),
];

impl Api {
    pub fn name(self) -> &'static str {
        match self {
            Api::Chat => "chat",
            Api::Messages => "messages",
            Api::Responses => "responses",
            Api::Embeddings => "embeddings",
            Api::CountTokens => "count_tokens",
            Api::Completions => "completions",
            Api::Moderations => "moderations",
            Api::Images => "images",
            Api::ImageEdits => "image_edits",
            Api::Speech => "speech",
            Api::Transcriptions => "transcriptions",
            Api::Translations => "translations",
            Api::Rerank => "rerank",
            Api::Realtime => "realtime",
            Api::Tools => "tools",
            Api::Other => "other",
        }
    }

    /// Whether clients send files in a form instead of JSON.
    pub fn is_form(self) -> bool {
        matches!(self, Api::ImageEdits | Api::Transcriptions | Api::Translations)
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
    // Claude Code checks this before its first request.
    let mut apis = Router::new().route("/api/hello", head(|| async {})).route("/v1/models", get(models)).route("/v1/realtime", get(realtime));
    // Agents that use both protocols have one address for a provider. Only OpenAI's part of it ends in /v1.
    let mut without_v1 = Router::new().route("/models", get(models));
    for (path, name) in PATHS {
        apis = apis.route(&format!("/v1{path}"), api(name));
        if !name.is_anthropic() {
            without_v1 = without_v1.route(path, api(name));
        }
    }
    apis.clone()
        // Each provider also has an address of its own, for coding agents that sign in to it themselves.
        .nest("/{provider}", apis.merge(without_v1))
        .route("/pass/{provider}/{*path}", any(pass))
        .route("/mcp", post(mcp))
        .route("/mcp/{server}", post(mcp))
        .route("/healthz", get(health))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .merge(console::router(&app))
        .with_state(app)
}

async fn pass(State(app): State<Arc<App>>, Path((name, _)): Path<(String, String)>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    // The exact text of the address, because some providers sign it or use encoded slashes.
    let path = uri.path_and_query().map_or("", |p| p.as_str());
    let path = path.trim_start_matches("/pass/").split_once('/').map_or("", |(_, rest)| rest);
    proxy::pass(app, &name, path, method, headers, body).await
}

#[derive(Deserialize)]
struct Model {
    model: String,
}

async fn realtime(
    State(app): State<Arc<App>>,
    only: Option<Path<String>>,
    Query(wanted): Query<Model>,
    headers: HeaderMap,
    socket: WebSocketUpgrade,
) -> Response {
    realtime::handle(app, only.map(|p| p.0), wanted.model, headers, socket).await
}

async fn mcp(State(app): State<Arc<App>>, only: Option<Path<String>>, headers: HeaderMap, body: Bytes) -> Response {
    mcp::handle(app, only.map(|p| p.0), headers, body).await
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

/// The Meterhouse key, wherever an app can put it.
pub fn key(headers: &HeaderMap) -> Option<&str> {
    header(headers, "x-meterhouse-key")
        .or_else(|| header(headers, "x-api-key").filter(|k| k.starts_with(KEY_PREFIX)))
        .or_else(|| bearer(headers).filter(|k| k.starts_with(KEY_PREFIX)))
}

pub async fn authenticate(app: &App, headers: &HeaderMap) -> Result<Caller, (StatusCode, String)> {
    let Some(key) = key(headers) else {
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
