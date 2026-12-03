//! People's own accounts at MCP servers.
//!
//! The server says where to sign in (RFC 9728 and 8414), and Meterhouse introduces itself there (RFC 7591).

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use axum::http::{StatusCode, header};
use base64::{Engine, engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    config::{Auth, Provider},
    mcp,
    server::App,
    sign_in::{self, Tokens},
    sso::{Callback, form},
    store::{hash, random_text},
};

/// What renews a sign-in.
#[derive(Serialize, Deserialize)]
pub struct Client {
    /// The MCP server this is for. No other one gets the token.
    pub server: String,
    resource: String,
    token_url: String,
    id: String,
    secret: String,
    /// Send the secret in a header.
    basic: bool,
}

#[derive(Serialize, Deserialize)]
struct Started {
    client: Client,
    issuer: String,
    verifier: String,
}

/// People sign in to this one themselves.
pub fn is_own(provider: &Provider) -> bool {
    provider.auth == Auth::SignIn && mcp::is_server(provider)
}

fn redirect(app: &App) -> String {
    format!("{}/tools", app.config().public_url)
}

/// `name="value"` in a header.
fn quoted<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.split_once(&format!("{name}=\""))?.1.split('"').next()
}

/// The first of these pages that has the field.
async fn read(app: &App, pages: Vec<String>, field: &str) -> Option<Value> {
    for page in pages {
        let Ok(reply) = app.http.get(&page).header(header::ACCEPT, "application/json").send().await else { continue };
        match reply.json::<Value>().await {
            Ok(found) if !found[field].is_null() => return Some(found),
            _ => {}
        }
    }
    None
}

/// Where it says something about itself. The path of its address comes last.
fn pages(site: &Url, kind: &str) -> Vec<String> {
    let origin = site.origin().ascii_serialization();
    let path = site.path().trim_end_matches('/');
    let mut pages = vec![format!("{origin}/.well-known/{kind}{path}"), format!("{origin}/.well-known/{kind}")];
    pages.dedup();
    pages
}

/// The page where someone signs in.
pub async fn start(app: &App, user: i64, name: &str, provider: &Provider) -> Result<String> {
    ensure!(is_own(provider) && provider.enabled, "people do not sign in to {} themselves", provider.title);
    let server = Url::parse(&provider.base_url)?;
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    let request = app.http.post(server.clone()).json(&hello).header(header::ACCEPT, "application/json, text/event-stream");
    let reply = request.send().await.map_err(|e| e.without_url()).with_context(|| format!("cannot reach {}", provider.title))?;
    let asks = reply.headers().get(header::WWW_AUTHENTICATE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();

    let mut about = pages(&server, "oauth-protected-resource");
    if let Some(page) = quoted(&asks, "resource_metadata") {
        about.insert(0, page.into());
    }
    let about = read(app, about, "authorization_servers").await.unwrap_or_default();
    let resource = about["resource"].as_str().unwrap_or(&provider.base_url);
    // Otherwise a server could ask for someone's access to another one.
    ensure!(Url::parse(resource)?.origin() == server.origin(), "{} asks for access to {resource}", provider.title);
    let issuer = about["authorization_servers"][0].as_str().map_or_else(|| server.origin().ascii_serialization(), String::from);
    let site = Url::parse(&issuer)?;
    let mut places = pages(&site, "oauth-authorization-server");
    places.extend(pages(&site, "openid-configuration"));
    places.push(format!("{}/.well-known/openid-configuration", issuer.trim_end_matches('/')));
    let place = read(app, places, "authorization_endpoint").await;
    let place = place.with_context(|| format!("{} does not say where people sign in", provider.title))?;
    let text = |name: &str| place[name].as_str().unwrap_or_default();
    let has = |name: &str, value: &str| place[name].as_array().is_some_and(|all| all.iter().any(|v| v == value));

    let scopes = about["scopes_supported"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
    let mut scope = quoted(&asks, "scope").map_or(scopes, String::from);
    // Without it, some services end the sign-in after an hour.
    if !scope.is_empty() && has("scopes_supported", "offline_access") && !scope.split(' ').any(|s| s == "offline_access") {
        scope += " offline_access";
    }
    let (id, secret) = match &provider.client_id {
        Some(id) => (id.clone(), provider.key.clone().unwrap_or_default()),
        None => introduce(app, provider, text("registration_endpoint"), &scope).await?,
    };
    let basic = place["token_endpoint_auth_methods_supported"].is_array() && !has("token_endpoint_auth_methods_supported", "client_secret_post");
    let (state, verifier) = (random_text(), random_text() + &random_text());
    let challenge = URL_SAFE_NO_PAD.encode(hash(&verifier));
    let mut url = Url::parse(text("authorization_endpoint"))?;
    ensure!(matches!(url.scheme(), "https" | "http"), "{} has an unusable sign-in page", provider.title);
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", &id),
        ("redirect_uri", &redirect(app)),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("resource", resource),
    ]);
    if !scope.is_empty() {
        url.query_pairs_mut().append_pair("scope", &scope);
    }
    let client = Client { server: provider.base_url.clone(), resource: resource.into(), token_url: text("token_endpoint").into(), id, secret, basic };
    let details = serde_json::to_string(&Started { client, issuer, verifier })?;
    let pool = &app.store.pool;
    sqlx::query("DELETE FROM started_sign_ins WHERE at < now() - interval '1 hour'").execute(pool).await?;
    sqlx::query("INSERT INTO started_sign_ins (state, user_id, provider, details) VALUES ($1, $2, $3, $4)")
        .bind(hash(&state))
        .bind(user)
        .bind(name)
        .bind(app.store.seal.close(&details))
        .execute(pool)
        .await?;
    Ok(url.into())
}

/// Tells the sign-in service about Meterhouse, and gets a name and maybe a secret.
async fn introduce(app: &App, provider: &Provider, url: &str, scope: &str) -> Result<(String, String)> {
    ensure!(!url.is_empty(), "{} only lets in apps it knows. An administrator has to enter a client ID for it", provider.title);
    let mut us = json!({
        "client_name": "Meterhouse",
        "redirect_uris": [redirect(app)],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    if !scope.is_empty() {
        us["scope"] = scope.into();
    }
    let reply: Value = app.http.post(url).json(&us).send().await?.json().await?;
    match reply["client_id"].as_str() {
        Some(id) => Ok((id.into(), reply["client_secret"].as_str().unwrap_or_default().into())),
        None => bail!("{} did not let Meterhouse in: {}", provider.title, reason(&reply)),
    }
}

fn reason(reply: &Value) -> &str {
    reply["error_description"].as_str().or(reply["error"].as_str()).unwrap_or("no reason given")
}

/// Saves the sign-in of someone who came back, and says which server it is for.
pub async fn finish(app: &App, user: i64, back: Callback) -> Result<String> {
    let sql = "DELETE FROM started_sign_ins WHERE state = $1 AND user_id = $2 AND at > now() - interval '1 hour' RETURNING provider, details";
    let found: Option<(String, Vec<u8>)> = sqlx::query_as(sql).bind(hash(&back.state)).bind(user).fetch_optional(&app.store.pool).await?;
    let (name, details) = found.context("this sign-in took too long, or someone else started it. Try again")?;
    if let Some(error) = back.error {
        bail!("{}", back.error_description.unwrap_or(error));
    }
    let Started { client, issuer, verifier } = serde_json::from_str(&app.store.seal.open(&details)?)?;
    let from = back.iss.as_ref().is_none_or(|iss| iss.trim_end_matches('/') == issuer.trim_end_matches('/'));
    ensure!(from, "this sign-in came from another service. Try again");
    let grant = [("grant_type", "authorization_code"), ("code", &back.code), ("redirect_uri", &redirect(app)), ("code_verifier", &verifier)];
    match tokens(app, &client, &grant).await? {
        Ok(tokens) => sign_in::save(&app.store.pool, &app.store, user, &name, &tokens, Some(&client)).await?,
        Err(reason) => bail!("the sign-in failed: {reason}"),
    }
    Ok(name)
}

/// The inner error is the service's reason, such as `invalid_grant`.
pub async fn tokens(app: &App, client: &Client, grant: &[(&str, &str)]) -> Result<Result<Tokens, String>> {
    let mut fields = grant.to_vec();
    fields.extend([("client_id", client.id.as_str()), ("resource", &client.resource)]);
    let mut request = app.http.post(&client.token_url).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if !client.secret.is_empty() && client.basic {
        let both = [form(&[("", &client.id)]), form(&[("", &client.secret)])].map(|part| part.trim_start_matches('=').to_string());
        request = request.header(header::AUTHORIZATION, format!("Basic {}", STANDARD.encode(both.join(":"))));
    } else if !client.secret.is_empty() {
        fields.push(("client_secret", &client.secret));
    }
    let reply = request.header(header::ACCEPT, "application/json").body(form(&fields)).timeout(Duration::from_secs(10)).send().await?;
    let status: StatusCode = reply.status();
    sign_in::read(status, reply.json().await.with_context(|| format!("the sign-in service answered {status}"))?)
}

pub async fn end(app: &App, user: i64, name: &str) -> Result<()> {
    sqlx::query("DELETE FROM sign_ins WHERE user_id = $1 AND provider = $2").bind(user).bind(name).execute(&app.store.pool).await?;
    Ok(())
}
