//! The web console and the API behind it.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::anyhow;
use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::{HeaderMap, Method, StatusCode, Uri, header, request::Parts},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use axum_extra::extract::Query;
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    config::{self, Auth, Billing},
    people::{self, Me, Role},
    report::{self, Filter, Page},
    server::App,
    settings, sign_in,
};

static PAGES: Dir = include_dir!("$CARGO_MANIFEST_DIR/web/dist");

pub struct Problem(StatusCode, String);

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for Problem {
    fn from(error: E) -> Self {
        let error: anyhow::Error = error.into();
        if error.downcast_ref::<sqlx::Error>().is_some() {
            tracing::error!(error = format!("{error:#}"), "console request failed");
            return Self(StatusCode::INTERNAL_SERVER_ERROR, "Meterhouse cannot reach its database".into());
        }
        Self(StatusCode::BAD_REQUEST, format!("{error:#}"))
    }
}

type Reply = Result<Json<Value>, Problem>;

const DONE: Reply = Ok(Json(Value::Null));

const COOKIE: &str = "meterhouse_session";

fn session_token(headers: &HeaderMap) -> Option<&str> {
    let cookies = headers.get_all(header::COOKIE).into_iter().filter_map(|c| c.to_str().ok());
    cookies.flat_map(|c| c.split("; ")).find_map(|c| c.strip_prefix(COOKIE)?.strip_prefix('='))
}

impl FromRequestParts<Arc<App>> for Me {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        let me = match session_token(&parts.headers) {
            Some(token) => people::session(&app.store.pool, token).await?,
            None => None,
        };
        me.ok_or_else(|| Problem(StatusCode::UNAUTHORIZED, "Sign in first".into()))
    }
}

impl Me {
    /// Whose data this person may see: everyone's, or their own.
    fn scope(&self) -> Option<i64> {
        (self.role != Role::Admin).then_some(self.id)
    }
}

struct Admin(Me);

impl FromRequestParts<Arc<App>> for Admin {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        match Me::from_request_parts(parts, app).await? {
            me if me.role == Role::Admin => Ok(Self(me)),
            _ => Err(Problem(StatusCode::FORBIDDEN, "Only administrators can do this".into())),
        }
    }
}

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/me", get(me))
        .route("/api/accept", post(accept))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/password", put(password))
        .route("/api/preferences", put(preferences))
        .route("/api/usage", get(usage))
        .route("/api/trend", get(trend))
        .route("/api/requests", get(requests))
        .route("/api/models", get(models))
        .route("/api/keys", get(keys).post(create_key))
        .route("/api/keys/{prefix}", delete(revoke_key))
        .route("/api/people", get(list_people).post(add_person))
        .route("/api/people/{id}", put(change_person))
        .route("/api/people/{id}/link", post(person_link))
        .route("/api/providers", get(providers))
        .route("/api/providers/{name}", put(change_provider).delete(remove_provider))
        .route("/api/routes", get(routes))
        .route("/api/routes/{name}", put(set_route))
        .route("/api/subscriptions", get(subscriptions))
        .route("/api/subscriptions/{name}", post(start_sign_in).delete(end_sign_in))
        .route("/api/subscriptions/{name}/limits", get(limits))
        .fallback(page)
}

async fn page(method: Method, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if method != Method::GET || path.starts_with("api/") || path.starts_with("v1/") {
        return (StatusCode::NOT_FOUND, Json(json!({"error": {"message": "There is nothing at this address"}}))).into_response();
    }
    // The console's own addresses, such as /keys, all load the same page.
    let Some(file) = PAGES.get_file(path).or_else(|| PAGES.get_file("index.html")) else {
        return (StatusCode::NOT_FOUND, "This build has no console. Run: npm --prefix web run build\n").into_response();
    };
    let kind = match file.path().extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    // Files in assets/ have a new name whenever they change.
    let cache = if path.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    let policy = "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'";
    let headers = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, cache),
        (header::CONTENT_SECURITY_POLICY, policy),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, file.contents()).into_response()
}

async fn me(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    let me = match session_token(&headers) {
        Some(token) => people::session(&app.store.pool, token).await?,
        None => None,
    };
    let setup = me.is_none() && people::needs_setup(&app.store.pool).await?;
    let preferences = match &me {
        Some(me) => people::preferences(&app.store.pool, me.id).await?,
        None => json!({}),
    };
    Ok(Json(json!({"me": me, "setup": setup, "preferences": preferences, "version": env!("CARGO_PKG_VERSION")})))
}

/// Signs someone in by setting the session cookie.
async fn start_session(app: &App, headers: &HeaderMap, user: i64) -> Result<Response, Problem> {
    let token = people::start_session(&app.store.pool, user).await?;
    let https = app.config().public_url.starts_with("https://")
        || headers.get("x-forwarded-proto").is_some_and(|p| p == "https");
    let secure = if https { "; Secure" } else { "" };
    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000{secure}");
    Ok(([(header::SET_COOKIE, cookie)], Json(Value::Null)).into_response())
}

#[derive(Deserialize)]
struct Accept {
    token: String,
    #[serde(default)]
    email: String,
    password: String,
}

async fn accept(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Json(body): Json<Accept>,
) -> Result<Response, Problem> {
    let user = people::accept(&app.store.pool, &body.token, &body.email, &body.password).await?;
    start_session(&app, &headers, user).await
}

#[derive(Deserialize)]
struct Login {
    email: String,
    password: String,
}

async fn login(State(app): State<Arc<App>>, headers: HeaderMap, Json(body): Json<Login>) -> Result<Response, Problem> {
    const PAUSE: Duration = Duration::from_secs(15 * 60);
    let email = body.email.trim().to_lowercase();
    {
        let mut failures = app.failures.lock().unwrap();
        failures.retain(|_, (_, last)| last.elapsed() < PAUSE);
        if failures.get(&email).is_some_and(|(count, _)| *count >= 10) {
            let message = "Too many attempts. Try again in 15 minutes, or ask an administrator for a new link";
            return Err(Problem(StatusCode::TOO_MANY_REQUESTS, message.into()));
        }
    }
    match people::check_password(&app.store.pool, &email, &body.password).await? {
        Some(user) => {
            app.failures.lock().unwrap().remove(&email);
            start_session(&app, &headers, user).await
        }
        None => {
            let mut failures = app.failures.lock().unwrap();
            let (count, last) = failures.entry(email).or_insert((0, Instant::now()));
            (*count, *last) = (*count + 1, Instant::now());
            Err(Problem(StatusCode::UNAUTHORIZED, "Wrong email or password".into()))
        }
    }
}

async fn logout(State(app): State<Arc<App>>, headers: HeaderMap) -> Reply {
    if let Some(token) = session_token(&headers) {
        people::end_session(&app.store.pool, token).await?;
    }
    DONE
}

#[derive(Deserialize)]
struct NewPassword {
    current: String,
    new: String,
}

async fn password(State(app): State<Arc<App>>, me: Me, Json(body): Json<NewPassword>) -> Reply {
    if people::check_password(&app.store.pool, &me.email, &body.current).await?.is_none() {
        return Err(anyhow!("The current password is wrong").into());
    }
    people::set_password(&app.store.pool, me.id, &body.new).await?;
    DONE
}

async fn preferences(State(app): State<Arc<App>>, me: Me, Json(body): Json<Value>) -> Reply {
    people::set_preferences(&app.store.pool, me.id, &body).await?;
    DONE
}

#[derive(Deserialize)]
#[serde(default)]
struct Grouping {
    by: String,
    step: String,
    zone: String,
}

impl Default for Grouping {
    fn default() -> Self {
        Self { by: String::new(), step: "day".into(), zone: "UTC".into() }
    }
}

async fn usage(State(app): State<Arc<App>>, me: Me, Query(g): Query<Grouping>, Query(f): Query<Filter>) -> Reply {
    Ok(Json(json!(report::usage(&app.store.pool, &g.by, &f, me.scope()).await?)))
}

async fn trend(State(app): State<Arc<App>>, me: Me, Query(g): Query<Grouping>, Query(f): Query<Filter>) -> Reply {
    Ok(Json(json!(report::trend(&app.store.pool, &g.by, &g.step, &g.zone, &f, me.scope()).await?)))
}

async fn requests(State(app): State<Arc<App>>, me: Me, Query(page): Query<Page>, Query(f): Query<Filter>) -> Reply {
    Ok(Json(json!(report::requests(&app.store.pool, &f, &page, me.scope()).await?)))
}

/// Every model people can ask for by its full name, with its price per million tokens if it is known.
async fn models(State(app): State<Arc<App>>, _: Me) -> Reply {
    let config = app.config();
    let usable = config.providers.iter().filter(|(_, p)| p.problem().is_none());
    let models = usable.flat_map(|(name, provider)| {
        let (app, config) = (&app, &config);
        app.models.names(name, provider).into_iter().map(move |model| {
            let price = app.models.price(config, name, &model).map(|p| p.price);
            json!({
                "name": format!("{name}/{model}"),
                "provider": name,
                "billing": provider.billing,
                "input_price": price.map(|p| p.input),
                "output_price": price.map(|p| p.output),
            })
        })
    });
    Ok(Json(json!(models.collect::<Vec<_>>())))
}

async fn keys(State(app): State<Arc<App>>, me: Me) -> Reply {
    Ok(Json(json!(app.store.keys(me.scope()).await?)))
}

#[derive(Deserialize)]
struct NewKey {
    /// Administrators can create keys for others.
    email: Option<String>,
    project: Option<String>,
}

async fn create_key(State(app): State<Arc<App>>, me: Me, Json(body): Json<NewKey>) -> Reply {
    let email = body.email.filter(|_| me.role == Role::Admin).unwrap_or(me.email);
    let key = app.store.create_key(&email, body.project.as_deref()).await?;
    Ok(Json(json!({"key": key})))
}

async fn revoke_key(State(app): State<Arc<App>>, me: Me, Path(prefix): Path<String>) -> Reply {
    app.store.revoke_key(&prefix, me.scope()).await?;
    DONE
}

async fn list_people(State(app): State<Arc<App>>, _: Admin) -> Reply {
    Ok(Json(json!(people::list(&app.store.pool).await?)))
}

#[derive(Deserialize)]
struct NewPerson {
    email: String,
    role: Role,
}

async fn add_person(State(app): State<Arc<App>>, Admin(me): Admin, Json(body): Json<NewPerson>) -> Reply {
    let id = people::add(&app.store.pool, &body.email).await?;
    if id == me.id {
        return Err(anyhow!("That is you").into());
    }
    people::set_role(&app.store.pool, id, body.role).await?;
    Ok(Json(json!({"link": people::invite(&app.store.pool, Some(id)).await?})))
}

#[derive(Deserialize)]
struct PersonChange {
    role: Option<Role>,
    disabled: Option<bool>,
}

async fn change_person(
    State(app): State<Arc<App>>,
    Admin(me): Admin,
    Path(id): Path<i64>,
    Json(body): Json<PersonChange>,
) -> Reply {
    // So there is always an administrator left.
    if id == me.id {
        return Err(anyhow!("Ask another administrator to change your own account").into());
    }
    if let Some(role) = body.role {
        people::set_role(&app.store.pool, id, role).await?;
    }
    if let Some(disabled) = body.disabled {
        people::set_disabled(&app.store.pool, id, disabled).await?;
    }
    DONE
}

async fn person_link(State(app): State<Arc<App>>, _: Admin, Path(id): Path<i64>) -> Reply {
    Ok(Json(json!({"link": people::invite(&app.store.pool, Some(id)).await?})))
}

#[derive(Serialize)]
struct ProviderRow<'a> {
    name: &'a str,
    title: &'a str,
    base_url: &'a str,
    auth: Auth,
    billing: Billing,
    enabled: bool,
    built_in: bool,
    in_file: bool,
    key_in_file: bool,
    has_key: bool,
    problem: Option<String>,
    models: usize,
}

async fn providers(State(app): State<Arc<App>>, _: Admin) -> Reply {
    let config = app.config();
    let rows = config.providers.iter().map(|(name, p)| ProviderRow {
        name,
        title: &p.title,
        base_url: &p.base_url,
        auth: p.auth,
        billing: p.billing,
        enabled: p.enabled,
        built_in: config::is_built_in(name),
        in_file: p.in_file,
        key_in_file: p.key_in_file,
        has_key: p.key.is_some(),
        problem: p.problem(),
        models: app.models.names(name, p).len(),
    });
    Ok(Json(json!(rows.collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct ProviderChange {
    #[serde(default)]
    settings: toml::Table,
    key: Option<String>,
}

async fn change_provider(
    State(app): State<Arc<App>>,
    _: Admin,
    Path(name): Path<String>,
    Json(body): Json<ProviderChange>,
) -> Reply {
    let path = app.settings_path().await;
    settings::change_provider(&app.store, &path, &name, body.settings, body.key.as_deref()).await?;
    app.reload().await?;
    DONE
}

async fn remove_provider(State(app): State<Arc<App>>, _: Admin, Path(name): Path<String>) -> Reply {
    settings::remove_provider(&app.store, &name).await?;
    app.reload().await?;
    DONE
}

async fn routes(State(app): State<Arc<App>>, _: Me) -> Reply {
    let config = app.config();
    let rows = config.routes.iter().map(|(name, targets)| {
        json!({"name": name, "targets": targets, "in_file": config.file_routes.contains(name)})
    });
    Ok(Json(rows.collect()))
}

async fn set_route(
    State(app): State<Arc<App>>,
    _: Admin,
    Path(name): Path<String>,
    Json(targets): Json<Vec<String>>,
) -> Reply {
    settings::set_route(&app.store, &app.settings_path().await, &name, &targets).await?;
    app.reload().await?;
    DONE
}

/// Seats that people can use with their own subscription.
async fn subscriptions(State(app): State<Arc<App>>, me: Me) -> Reply {
    let sql = "SELECT provider FROM sign_ins WHERE user_id = $1";
    let signed_in: Vec<String> = sqlx::query_scalar(sql).bind(me.id).fetch_all(&app.store.pool).await?;
    let config = app.config();
    let waiting = app.sign_ins.lock().unwrap();
    let seats = config.providers.iter().filter(|(_, p)| p.billing == Billing::Seat && p.problem().is_none());
    let rows = seats.map(|(name, p)| {
        json!({"name": name, "title": p.title, "auth": p.auth, "sign_in_url": p.sign_in_url, "signed_in": signed_in.contains(name),
               "problem": waiting.get(&(me.id, name.clone()))})
    });
    Ok(Json(rows.collect()))
}

async fn start_sign_in(State(app): State<Arc<App>>, me: Me, Path(name): Path<String>) -> Reply {
    let config = app.config();
    let provider = config.providers.get(&name).ok_or_else(|| anyhow!("no provider has that name"))?;
    let pending = sign_in::Account::new(&name, provider)?.start(&app.http).await?;
    let reply = json!({"link": pending.link, "code": pending.code});
    let id = (me.id, name.clone());
    app.sign_ins.lock().unwrap().remove(&id);
    tokio::spawn({
        let (app, config) = (app.clone(), config.clone());
        async move {
            let Ok(account) = sign_in::Account::new(&name, &config.providers[&name]) else { return };
            if let Err(error) = account.finish(&app.http, &app.store, me.id, pending).await {
                app.sign_ins.lock().unwrap().insert(id, format!("{error:#}"));
            }
        }
    });
    Ok(Json(reply))
}

async fn end_sign_in(State(app): State<Arc<App>>, me: Me, Path(name): Path<String>) -> Reply {
    let config = app.config();
    let provider = config.providers.get(&name).ok_or_else(|| anyhow!("no provider has that name"))?;
    sign_in::Account::new(&name, provider)?.end(&app.http, &app.store, me.id).await?;
    DONE
}

async fn limits(State(app): State<Arc<App>>, me: Me, Path(name): Path<String>) -> Reply {
    let config = app.config();
    let provider = config.providers.get(&name).ok_or_else(|| anyhow!("no provider has that name"))?;
    let account = sign_in::Account::new(&name, provider)?;
    let token = sign_in::token(&app, me.id, &name, provider).await.map_err(|(s, m)| Problem(s, m))?;
    Ok(Json(account.limits(&app.http, &token.unwrap_or_default()).await?))
}
