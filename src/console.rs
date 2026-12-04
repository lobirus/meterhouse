//! The web console and the API behind it.

use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, anyhow};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{ConnectInfo, FromRequestParts, Path, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header, request::Parts},
    response::{IntoResponse, Redirect, Response},
    routing::{delete, get, post, put},
};
use axum_extra::extract::Query;
use chrono::{TimeDelta, Utc};
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    accounts, archive, audit,
    config::{self, Auth, Billing, Price},
    mcp, notify, options,
    people::{self, Me, Role},
    prompts, proxy,
    report::{self, Filter, Page},
    routing::Route,
    rules::{Each, Rule, What},
    server::{Api, App, bearer},
    scim, settings, sign_in, sso,
    store::{Caller, KEY_PREFIX, KeySettings},
    telemetry,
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

fn find_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let cookies = headers.get_all(header::COOKIE).into_iter().filter_map(|c| c.to_str().ok());
    cookies.flat_map(|c| c.split("; ")).find_map(|c| c.strip_prefix(name)?.strip_prefix('='))
}

fn session_token(headers: &HeaderMap) -> Option<&str> {
    find_cookie(headers, COOKIE)
}

impl FromRequestParts<Arc<App>> for Me {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        let key = bearer(&parts.headers).filter(|k| k.starts_with(KEY_PREFIX));
        let me = match (key, session_token(&parts.headers)) {
            (Some(key), _) => people::with_key(&app.store.pool, key).await?,
            (None, Some(token)) => people::session(&app.store.pool, token).await?,
            (None, None) => None,
        };
        me.ok_or_else(|| Problem(StatusCode::UNAUTHORIZED, "Sign in first".into()))
    }
}

/// Viewers may look at everything administrators see.
struct Admin;

impl FromRequestParts<Arc<App>> for Admin {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        match Me::from_request_parts(parts, app).await? {
            me if me.role == Role::Admin || me.role == Role::Viewer && parts.method == Method::GET => Ok(Self),
            _ => Err(Problem(StatusCode::FORBIDDEN, "Only administrators can do this".into())),
        }
    }
}

/// Settings can hold secrets, so only administrators see them.
pub struct Owner(pub Me);

impl FromRequestParts<Arc<App>> for Owner {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        match Me::from_request_parts(parts, app).await? {
            me if me.role == Role::Admin => Ok(Self(me)),
            _ => Err(Problem(StatusCode::FORBIDDEN, "Only administrators can do this".into())),
        }
    }
}

pub fn router(app: &Arc<App>) -> Router<Arc<App>> {
    Router::new()
        .route("/api/me", get(me))
        .route("/api/accept", post(accept))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/forgot", post(forgot))
        .route("/api/sso", get(sso_start))
        .route("/api/sso/callback", get(sso_finish))
        .route("/metrics", get(metrics))
        .route("/api/settings", get(all_settings))
        .route("/api/settings/{name}", put(change_settings))
        .route("/api/settings/{name}/test", post(test_settings))
        .route("/api/password", put(password))
        .route("/api/preferences", put(preferences))
        .route("/api/usage", get(usage))
        .route("/api/trend", get(trend))
        .route("/api/requests", get(requests))
        .route("/api/models", get(models))
        .route("/api/keys", get(keys).post(create_key))
        .route("/api/keys/{prefix}", delete(revoke_key).put(change_key))
        .route("/api/requests/{id}/text", get(request_text))
        .route("/api/audit", get(audit_log))
        .route("/api/rules", get(rules).post(add_rule))
        .route("/api/rules/{id}", put(change_rule).delete(remove_rule))
        .nest("/api/scim/v2", scim::router())
        .route("/api/teams", get(teams).post(add_team))
        .route("/api/teams/{id}", put(rename_team).delete(remove_team))
        .route("/api/people", get(list_people).post(add_person))
        .route("/api/people/{id}", put(change_person))
        .route("/api/people/{id}/link", post(person_link))
        .route("/api/providers", get(providers))
        .route("/api/providers/{name}", put(change_provider).delete(remove_provider))
        .route("/api/tools", get(tools))
        .route("/api/tools/sign-in", post(finish_tool_sign_in))
        .route("/api/tools/{name}/sign-in", post(start_tool_sign_in).delete(end_tool_sign_in))
        .route("/api/try", post(try_model))
        .route("/api/prompts", get(all_prompts))
        .route("/api/prompts/{name}", put(save_prompt).delete(remove_prompt))
        .route("/api/prices", put(set_price))
        .route("/api/routes", get(routes))
        .route("/api/routes/{name}", put(set_route))
        .route("/api/subscriptions", get(subscriptions))
        .route("/api/subscriptions/{name}", post(start_sign_in).delete(end_sign_in))
        .route("/api/subscriptions/{name}/limits", get(limits))
        .route_layer(axum::middleware::from_fn_with_state(app.clone(), audit::watch))
        .fallback(page)
}

async fn page(method: Method, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if method != Method::GET || ["api/", "v1/", ".well-known/"].iter().any(|own| path.starts_with(own)) {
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

async fn me(State(app): State<Arc<App>>, me: Result<Me, Problem>) -> Reply {
    let me = match me {
        Ok(me) => Some(me),
        Err(Problem(StatusCode::UNAUTHORIZED, _)) => None,
        Err(problem) => return Err(problem),
    };
    let setup = me.is_none() && people::needs_setup(&app.store.pool).await?;
    let preferences = match &me {
        Some(me) => people::preferences(&app.store.pool, me.id).await?,
        None => json!({}),
    };
    let config = app.config();
    let sso = &config.options.sso;
    let me_is_admin = me.as_ref().is_some_and(|me| me.role == Role::Admin);
    Ok(Json(json!({
        "me": me, "setup": setup, "preferences": preferences, "version": env!("CARGO_PKG_VERSION"),
        "sso": sso.is_on().then(|| if sso.title.is_empty() { "your company account" } else { &sso.title }),
        "passwords": !(sso.is_on() && sso.only),
        "email": config.options.email.is_on(),
        "update": app.update.lock().unwrap().clone().filter(|_| me_is_admin && config.options.general.check_updates),
    })))
}

fn cookie(app: &App, headers: &HeaderMap, name: &str, value: &str, rest: &str) -> String {
    let https = app.config().public_url.starts_with("https://")
        || headers.get("x-forwarded-proto").is_some_and(|p| p == "https");
    format!("{name}={value}; HttpOnly; {rest}{}", if https { "; Secure" } else { "" })
}

/// The cookie that keeps someone signed in.
async fn session_cookie(app: &App, headers: &HeaderMap, user: i64) -> Result<String, Problem> {
    let token = people::start_session(&app.store.pool, user).await?;
    Ok(cookie(app, headers, COOKIE, &token, "Path=/; SameSite=Strict; Max-Age=2592000"))
}

async fn start_session(app: &App, headers: &HeaderMap, user: i64) -> Result<Response, Problem> {
    let cookie = session_cookie(app, headers, user).await?;
    Ok(([(header::SET_COOKIE, cookie)], Json(Value::Null)).into_response())
}

const SSO_COOKIE: &str = "meterhouse_sso";

/// The sign-in page shows what went wrong.
fn failed_sso(error: anyhow::Error) -> Response {
    let mut url = reqwest::Url::parse("http://x/").expect("a valid address");
    url.query_pairs_mut().append_pair("problem", &format!("{error:#}"));
    Redirect::to(&format!("/?{}", url.query().unwrap_or_default())).into_response()
}

async fn sso_start(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    match sso::start(&app).await {
        Ok((url, remember)) => {
            let cookie = cookie(&app, &headers, SSO_COOKIE, &remember, "Path=/api/sso; SameSite=Lax; Max-Age=900");
            ([(header::SET_COOKIE, cookie)], Redirect::to(&url)).into_response()
        }
        Err(error) => failed_sso(error),
    }
}

async fn sso_finish(State(app): State<Arc<App>>, headers: HeaderMap, Query(back): Query<sso::Callback>) -> Response {
    let remembered = find_cookie(&headers, SSO_COOKIE).unwrap_or_default();
    let user = match sso::finish(&app, back, remembered).await {
        Ok(user) => user,
        Err(error) => return failed_sso(error),
    };
    let who: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1").bind(user).fetch_one(&app.store.pool).await.unwrap_or_default();
    if let Err(error) = audit::add(&app.store.pool, &who, "GET sso", "sso", &json!({}), None).await {
        tracing::error!(%error, "cannot write to the audit log");
    }
    match session_cookie(&app, &headers, user).await {
        Ok(cookie) => ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response(),
        Err(problem) => problem.into_response(),
    }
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
    let config = app.config();
    if config.options.sso.is_on() && config.options.sso.only {
        return Err(Problem(StatusCode::FORBIDDEN, "Sign in with your company account".into()));
    }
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

#[derive(Deserialize)]
struct Forgot {
    email: String,
}

/// Always gives the same answer, so nobody can find out who has an account.
async fn forgot(State(app): State<Arc<App>>, Json(body): Json<Forgot>) -> Reply {
    let sql = "SELECT id, email FROM users WHERE email = lower(trim($1)) AND disabled_at IS NULL";
    let found: Option<(i64, String)> = sqlx::query_as(sql).bind(&body.email).fetch_optional(&app.store.pool).await?;
    if let Some((id, email)) = found.filter(|_| app.config().options.email.is_on()) {
        let again = Utc::now() + TimeDelta::minutes(5);
        if notify::first(&app.store.pool, &format!("password {id}"), again).await? {
            // Takes a moment, which would also give it away.
            tokio::spawn(async move { notify::invite(&app, id, &email, false).await });
        }
    }
    DONE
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
    let failing = app.health.failing();
    let usable = config.providers.iter().filter(|(_, p)| p.problem().is_none());
    let models = usable.flat_map(|(name, provider)| {
        let (app, config, failing) = (&app, &config, &failing);
        app.models.names(name, provider).into_iter().map(move |model| {
            let price = app.models.price(config, name, &model);
            json!({
                "name": format!("{name}/{model}"),
                "provider": name,
                "billing": provider.billing,
                "input_price": price.as_ref().map(|p| p.price.input),
                "output_price": price.as_ref().map(|p| p.price.output),
                "price": price.as_ref().map(|p| p.price),
                "tiers": price.map(|p| p.tiers),
                "own_price": config.own_prices.contains(&(name.clone(), model.clone())),
                "facts": app.models.facts(provider, &model),
                "failing": failing.iter().any(|(p, m)| p == name && *m == model),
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
    #[serde(flatten)]
    settings: KeySettings,
}

async fn create_key(State(app): State<Arc<App>>, me: Me, Json(body): Json<NewKey>) -> Reply {
    let email = match body.email {
        Some(email) if !email.eq_ignore_ascii_case(&me.email) => {
            let person = people::find(&app.store.pool, &email).await?;
            // Administrators can create a person together with their key.
            if me.role != Role::Admin || person.is_some() {
                may_manage(&app, &me, person.unwrap_or(0)).await?;
            }
            email
        }
        _ => me.email,
    };
    let key = app.store.create_key(&email, &body.settings).await?;
    Ok(Json(json!({"key": key})))
}

/// People change their own keys, and those of the people they manage.
async fn may_change_key(app: &App, me: &Me, prefix: &str) -> Result<(), Problem> {
    let owner: Option<i64> = sqlx::query_scalar("SELECT user_id FROM api_keys WHERE prefix = $1").bind(prefix).fetch_optional(&app.store.pool).await?;
    match owner {
        Some(owner) if owner == me.id => Ok(()),
        owner => may_manage(app, me, owner.unwrap_or(0)).await,
    }
}

async fn change_key(State(app): State<Arc<App>>, me: Me, Path(prefix): Path<String>, Json(body): Json<Map<String, Value>>) -> Reply {
    may_change_key(&app, &me, &prefix).await?;
    // What was not sent stays as it is.
    let mut settings = json!(app.store.key_settings(&prefix).await?);
    settings.as_object_mut().expect("it has fields").extend(body);
    app.store.change_key(&prefix, &serde_json::from_value(settings)?).await?;
    DONE
}

async fn revoke_key(State(app): State<Arc<App>>, me: Me, Path(prefix): Path<String>) -> Reply {
    may_change_key(&app, &me, &prefix).await?;
    app.store.revoke_key(&prefix).await?;
    DONE
}

async fn list_people(State(app): State<Arc<App>>, me: Me) -> Reply {
    Ok(Json(json!(people::list(&app.store.pool, me.scope()).await?)))
}

/// Administrators manage everyone, and managers the users of their own team.
async fn may_manage(app: &App, me: &Me, person: i64) -> Result<(), Problem> {
    let theirs = match me.role {
        Role::Admin => return Ok(()),
        Role::Manager => people::list(&app.store.pool, me.scope()).await?.iter().any(|p| p.id == person && p.role == Role::User),
        _ => false,
    };
    match theirs {
        true => Ok(()),
        false => Err(Problem(StatusCode::FORBIDDEN, "Only administrators can do this".into())),
    }
}

#[derive(Deserialize)]
struct NewPerson {
    email: String,
    role: Role,
    #[serde(default)]
    team: String,
}

async fn add_person(State(app): State<Arc<App>>, me: Me, Json(mut body): Json<NewPerson>) -> Reply {
    let db = &app.store.pool;
    if me.role != Role::Admin {
        let Some(team) = me.team.filter(|_| me.role == Role::Manager) else {
            return Err(Problem(StatusCode::FORBIDDEN, "Only administrators can do this".into()));
        };
        if people::find(db, &body.email).await?.is_some() {
            return Err(anyhow!("{} already has an account. Ask an administrator to change their team", body.email).into());
        }
        (body.role, body.team) = (Role::User, team);
    }
    let id = people::add(db, &body.email).await?;
    if id == me.id {
        return Err(anyhow!("That is you").into());
    }
    people::set_role(db, id, body.role).await?;
    people::set_team(db, id, &body.team).await?;
    let (link, sent) = notify::invite(&app, id, &body.email, true).await?;
    Ok(Json(json!({"link": link, "sent": sent})))
}

#[derive(Deserialize)]
struct PersonChange {
    role: Option<Role>,
    disabled: Option<bool>,
    /// Empty for no team.
    team: Option<String>,
}

async fn change_person(
    State(app): State<Arc<App>>,
    me: Me,
    Path(id): Path<i64>,
    Json(body): Json<PersonChange>,
) -> Reply {
    may_manage(&app, &me, id).await?;
    // So there is always an administrator left.
    if id == me.id && (body.role.is_some() || body.disabled.is_some()) {
        return Err(anyhow!("Ask another administrator to change your own account").into());
    }
    if me.role != Role::Admin && (body.role.is_some() || body.team.is_some()) {
        return Err(Problem(StatusCode::FORBIDDEN, "Only administrators can do this".into()));
    }
    if let Some(team) = &body.team {
        people::set_team(&app.store.pool, id, team).await?;
    }
    if let Some(role) = body.role {
        people::set_role(&app.store.pool, id, role).await?;
    }
    if let Some(disabled) = body.disabled {
        people::set_disabled(&app.store.pool, id, disabled).await?;
    }
    DONE
}

async fn person_link(State(app): State<Arc<App>>, me: Me, Path(id): Path<i64>) -> Reply {
    may_manage(&app, &me, id).await?;
    let (email, joined): (String, bool) =
        sqlx::query_as("SELECT email, password_hash IS NOT NULL FROM users WHERE id = $1").bind(id).fetch_one(&app.store.pool).await?;
    let (link, sent) = notify::invite(&app, id, &email, !joined).await?;
    Ok(Json(json!({"link": link, "sent": sent})))
}

#[derive(Serialize)]
struct ProviderRow<'a> {
    name: &'a str,
    title: &'a str,
    base_url: &'a str,
    auth: Auth,
    billing: Billing,
    enabled: bool,
    pass: bool,
    /// It has tools instead of models.
    tools: bool,
    built_in: bool,
    in_file: bool,
    key_in_file: bool,
    has_key: bool,
    problem: Option<String>,
    /// One of its models keeps failing.
    failing: bool,
    /// Nothing if it cannot say which ones it has.
    models: Option<usize>,
}

async fn providers(State(app): State<Arc<App>>, _: Admin) -> Reply {
    let config = app.config();
    let failing = app.health.failing();
    let rows = config.providers.iter().map(|(name, p)| ProviderRow {
        name,
        title: &p.title,
        base_url: &p.base_url,
        auth: p.auth,
        billing: p.billing,
        enabled: p.enabled,
        pass: p.pass,
        tools: mcp::is_server(p),
        built_in: config::is_built_in(name),
        in_file: p.in_file,
        key_in_file: p.key_in_file,
        has_key: p.key.is_some(),
        problem: p.problem(),
        failing: failing.iter().any(|(provider, _)| provider == name),
        models: Some(app.models.names(name, p).len()).filter(|n| *n > 0 || p.catalog.is_some()),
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

/// Answers like the gateway does, for someone signed in to the console.
async fn try_model(State(app): State<Arc<App>>, me: Me, body: Bytes) -> Result<Response, Problem> {
    let caller = app.store.in_console(me.id, &me.email).await?;
    // A separate task, so usage is still recorded when the browser leaves.
    Ok(tokio::spawn(proxy::answer(app, Api::Chat, None, caller, HeaderMap::from_iter([(HeaderName::from_static("x-title"), HeaderValue::from_static("Console"))]), body, true)).await?)
}

async fn all_prompts(State(app): State<Arc<App>>, _: Me) -> Reply {
    Ok(Json(json!(prompts::list(&app.store.pool).await?)))
}

#[derive(Deserialize)]
struct PromptText {
    text: String,
}

fn may_write(me: &Me) -> Result<(), Problem> {
    match me.role {
        Role::Admin | Role::Manager => Ok(()),
        _ => Err(Problem(StatusCode::FORBIDDEN, "Only administrators and managers can change prompts".into())),
    }
}

async fn save_prompt(State(app): State<Arc<App>>, me: Me, Path(name): Path<String>, Json(body): Json<PromptText>) -> Reply {
    may_write(&me)?;
    Ok(Json(json!({"version": prompts::save(&app.store.pool, &name, &body.text, &me.email).await?})))
}

async fn remove_prompt(State(app): State<Arc<App>>, me: Me, Path(name): Path<String>) -> Reply {
    may_write(&me)?;
    prompts::remove(&app.store.pool, &name).await?;
    DONE
}

/// Every MCP server with its tools.
async fn tools(State(app): State<Arc<App>>, me: Me) -> Reply {
    let config = app.config();
    let found = mcp::all(&app, &config, me.id, &HeaderMap::new(), None).await;
    let sql = "SELECT provider FROM sign_ins WHERE user_id = $1";
    let signed_in: Vec<String> = sqlx::query_scalar(sql).bind(me.id).fetch_all(&app.store.pool).await?;
    let rows = found.into_iter().map(|(name, tools)| {
        let problem = tools.as_ref().err().cloned();
        json!({"name": name, "title": config.providers[&name].title, "tools": tools.unwrap_or_default(), "problem": problem,
               "own_account": accounts::is_own(&config.providers[&name]), "signed_in": signed_in.contains(&name)})
    });
    Ok(Json(rows.collect()))
}

/// Sign-in services can be slow, but nobody waits forever.
async fn soon<T>(work: impl Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    tokio::time::timeout(Duration::from_secs(40), work).await.unwrap_or_else(|_| Err(anyhow!("the sign-in service did not answer in time")))
}

async fn start_tool_sign_in(State(app): State<Arc<App>>, me: Me, Path(name): Path<String>) -> Reply {
    let config = app.config();
    let provider = config.providers.get(&name).ok_or_else(|| anyhow!("no server has that name"))?;
    Ok(Json(json!({"link": soon(accounts::start(&app, me.id, &name, provider)).await?})))
}

async fn finish_tool_sign_in(State(app): State<Arc<App>>, me: Me, Json(back): Json<sso::Callback>) -> Reply {
    Ok(Json(json!({"name": soon(accounts::finish(&app, me.id, back)).await?})))
}

async fn end_tool_sign_in(State(app): State<Arc<App>>, me: Me, Path(name): Path<String>) -> Reply {
    accounts::end(&app, me.id, &name).await?;
    DONE
}

#[derive(Deserialize)]
struct OwnPrice {
    /// `provider/model`
    model: String,
    /// Nothing goes back to the price that is known.
    price: Option<Price>,
}

async fn set_price(State(app): State<Arc<App>>, _: Admin, Json(body): Json<OwnPrice>) -> Reply {
    let (provider, model) = body.model.split_once('/').context("the model must be provider/model")?;
    if let Some(price) = &body.price {
        let all = [Some(price.input), Some(price.output), price.cache_read, price.cache_write, price.cache_write_1h];
        if all.into_iter().flatten().any(|p| p < 0.0) {
            return Err(anyhow!("a price cannot be below 0").into());
        }
    }
    settings::set_price(&app.store, &app.settings_path().await, provider, model, body.price).await?;
    app.reload().await?;
    DONE
}

async fn routes(State(app): State<Arc<App>>, _: Me) -> Reply {
    let config = app.config();
    let rows = config.routes.iter().map(|(name, route)| {
        let mut row = json!(route);
        row["name"] = json!(name);
        row["in_file"] = config.file_routes.contains(name).into();
        row
    });
    Ok(Json(rows.collect()))
}

async fn set_route(
    State(app): State<Arc<App>>,
    _: Admin,
    Path(name): Path<String>,
    Json(route): Json<Route>,
) -> Reply {
    settings::set_route(&app.store, &app.settings_path().await, &name, &route).await?;
    app.reload().await?;
    DONE
}

/// What was kept of a request, for the person it belongs to and for administrators.
async fn request_text(State(app): State<Arc<App>>, me: Me, Path(id): Path<i64>) -> Reply {
    let sql = "SELECT t.request, t.answer FROM texts t JOIN requests r ON r.id = t.request_id
               WHERE r.id = $1 AND t.delete_at > now() AND ($2 OR r.user_id = $3)";
    let kept: Option<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as(sql).bind(id).bind(me.role == Role::Admin).bind(me.id).fetch_optional(&app.store.pool).await?;
    let Some((request, answer)) = kept else { return Ok(Json(Value::Null)) };
    Ok(Json(json!({"request": app.store.seal.open(&request)?, "answer": app.store.seal.open(&answer)?})))
}

/// For Prometheus on the same machine, or with a key that manages Meterhouse.
async fn metrics(State(app): State<Arc<App>>, from: ConnectInfo<SocketAddr>, headers: HeaderMap, admin: Result<Admin, Problem>) -> Result<String, Problem> {
    // A proxy on this machine passes on requests from anywhere.
    let here = from.0.ip().to_canonical().is_loopback() && !headers.contains_key("x-forwarded-for");
    if !here {
        admin?;
    }
    Ok(app.telemetry.text())
}

/// What is set, without secrets, and what the console cannot change.
async fn all_settings(State(app): State<Arc<App>>, _: Owner) -> Reply {
    let config = app.config();
    let mut set = json!(config.written);
    for section in set.as_object_mut().into_iter().flat_map(|s| s.values_mut()) {
        for (name, value) in section.as_object_mut().into_iter().flatten() {
            // A text such as $SMTP_PASSWORD only says where the secret is.
            if options::SECRETS.contains(&name.as_str()) && value.as_str().is_some_and(|v| !v.is_empty() && !v.starts_with('$')) {
                *value = options::SAVED.into();
            }
        }
    }
    Ok(Json(json!({"set": set, "fixed": config.file_options, "public_url": config.public_url})))
}

async fn change_settings(State(app): State<Arc<App>>, _: Owner, Path(name): Path<String>, Json(body): Json<toml::Table>) -> Reply {
    settings::set_options(&app.store, &app.settings_path().await, &name, body).await?;
    app.reload().await?;
    DONE
}

async fn test_settings(State(app): State<Arc<App>>, Owner(me): Owner, Path(name): Path<String>) -> Reply {
    let config = app.config();
    let message = notify::Message {
        subject: "Meterhouse can reach you".into(),
        lines: vec!["This is a test. Alerts and reports will arrive the same way.".into()],
        link: Some(("Open Meterhouse", config.public_url.clone())),
    };
    match name.as_str() {
        "email" => notify::send(&app, &me.email, &message).await?,
        "alerts" if config.options.alerts.to.is_empty() => return Err(anyhow!("Nobody is notified yet").into()),
        "alerts" => {
            for to in &config.options.alerts.to {
                notify::send(&app, to, &message).await?;
            }
        }
        "export" => telemetry::test(&app).await?,
        "archive" => archive::test(&app).await?,
        "sso" => _ = sso::discover(&app, &config.options.sso).await?,
        _ => return Err(anyhow!("There is nothing to test").into()),
    }
    DONE
}

async fn audit_log(State(app): State<Arc<App>>, _: Admin, Query(f): Query<Filter>) -> Reply {
    Ok(Json(json!(audit::list(&app.store.pool, f.from, f.to).await?)))
}

/// The rules someone may see, and how much of each limit is used.
async fn rules(State(app): State<Arc<App>>, me: Me) -> Reply {
    let config = app.config();
    let everything = matches!(me.role, Role::Admin | Role::Viewer);
    let team = match me.role {
        Role::Manager => people::list(&app.store.pool, me.scope()).await?.into_iter().map(|p| p.email).collect(),
        _ => vec![me.email.clone()],
    };
    let as_caller = Caller {
        key_id: 0, user_id: me.id, team_id: me.team_id, project_id: None,
        key: String::new(), email: me.email.clone(), team: me.team.clone(), project: None,
    };
    let people = |rule: &Rule| rule.who.iter().filter_map(|w| w.strip_prefix("person:")).any(|p| team.iter().any(|e| e == p));
    let seen = config.rules.iter().filter(|r| everything || r.is_for(&as_caller) || people(r));
    let rows = seen.map(async |rule| {
        let mut used = rule.used(&app.store.pool, &config.time_zone, None).await?;
        if let (What::Limit(limit), false) = (&rule.what, everything) {
            used.retain(|u| match limit.each {
                Each::Person => team.contains(&u.name),
                Each::Team => me.team.as_ref() == Some(&u.name),
                Each::Together => true,
                Each::Project | Each::Key => false,
            });
        }
        let mut row = json!(rule);
        row["used"] = json!(used);
        Ok::<_, sqlx::Error>(row)
    });
    Ok(Json(futures_util::future::try_join_all(rows).await?.into()))
}

/// Managers make limits for their own team, and administrators any rule.
async fn may_rule(app: &App, me: &Me, rule: &Rule) -> Result<(), Problem> {
    let theirs = match (me.role, &me.team) {
        (Role::Admin, _) => return Ok(()),
        (Role::Manager, Some(team)) => {
            let people = people::list(&app.store.pool, me.scope()).await?;
            let mine = |who: &String| match who.split_once(':') {
                Some(("team", name)) => name == team,
                Some(("person", email)) => people.iter().any(|p| p.email == email),
                _ => false,
            };
            matches!(rule.what, What::Limit(_) | What::Allow | What::Block) && !rule.who.is_empty() && rule.who.iter().all(mine)
        }
        _ => false,
    };
    match theirs {
        true => Ok(()),
        false => Err(Problem(StatusCode::FORBIDDEN, "You can only make limits for your own team".into())),
    }
}

async fn add_rule(State(app): State<Arc<App>>, me: Me, Json(mut rule): Json<Rule>) -> Reply {
    may_rule(&app, &me, &rule).await?;
    rule.by_manager = me.role == Role::Manager;
    settings::set_rule(&app.store, None, &rule).await?;
    app.reload().await?;
    DONE
}

async fn saved_rule(app: &App, me: &Me, id: i64) -> Result<(), Problem> {
    let config = app.config();
    let rule = config.rules.iter().find(|r| r.id == Some(id)).ok_or_else(|| anyhow!("That rule was removed"))?;
    if me.role != Role::Admin && !rule.by_manager {
        return Err(Problem(StatusCode::FORBIDDEN, "An administrator made this rule".into()));
    }
    may_rule(app, me, rule).await
}

async fn change_rule(State(app): State<Arc<App>>, me: Me, Path(id): Path<i64>, Json(mut rule): Json<Rule>) -> Reply {
    saved_rule(&app, &me, id).await?;
    may_rule(&app, &me, &rule).await?;
    rule.by_manager = me.role == Role::Manager;
    settings::set_rule(&app.store, Some(id), &rule).await?;
    app.reload().await?;
    DONE
}

async fn remove_rule(State(app): State<Arc<App>>, me: Me, Path(id): Path<i64>) -> Reply {
    saved_rule(&app, &me, id).await?;
    settings::remove_rule(&app.store, id).await?;
    app.reload().await?;
    DONE
}

async fn teams(State(app): State<Arc<App>>, me: Me) -> Reply {
    Ok(Json(json!(people::teams(&app.store.pool, me.scope()).await?)))
}

#[derive(Deserialize)]
struct TeamName {
    name: String,
}

async fn add_team(State(app): State<Arc<App>>, _: Admin, Json(body): Json<TeamName>) -> Reply {
    people::add_team(&app.store.pool, &body.name).await?;
    DONE
}

async fn rename_team(State(app): State<Arc<App>>, _: Admin, Path(id): Path<i64>, Json(body): Json<TeamName>) -> Reply {
    let renamed = people::rename_team(&app.store.pool, id, &body.name).await?;
    settings::rename_in_rules(&app, &format!("team:{renamed}"), &format!("team:{}", body.name.trim())).await?;
    DONE
}

async fn remove_team(State(app): State<Arc<App>>, _: Admin, Path(id): Path<i64>) -> Reply {
    people::remove_team(&app.store.pool, id).await?;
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
