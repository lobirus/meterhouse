//! Who changed what.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use axum::{
    body::{Body, to_bytes},
    extract::{ConnectInfo, FromRequestParts, MatchedPath, Request, State},
    http::{Method, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::{options::SECRETS, people::Me, server::App};

#[derive(Serialize, sqlx::FromRow)]
pub struct Entry {
    pub id: i64,
    pub at: DateTime<Utc>,
    pub who: String,
    pub action: String,
    pub target: String,
    pub details: Value,
    pub address: Option<String>,
}

pub async fn list(db: &PgPool, from: Option<DateTime<Utc>>, to: Option<DateTime<Utc>>) -> sqlx::Result<Vec<Entry>> {
    let sql = "SELECT * FROM audit WHERE ($1 IS NULL OR at >= $1) AND ($2 IS NULL OR at < $2) ORDER BY id DESC LIMIT 20000";
    sqlx::query_as(sql).bind(from).bind(to).fetch_all(db).await
}

pub async fn add(db: &PgPool, who: &str, action: &str, target: &str, details: &Value, address: Option<String>) -> sqlx::Result<()> {
    let sql = "INSERT INTO audit (who, action, target, details, address) VALUES ($1, $2, $3, $4, $5)";
    sqlx::query(sql).bind(who).bind(action).bind(target).bind(details).bind(address).execute(db).await.map(|_| ())
}

/// Leaves out what nobody should read later.
fn without_secrets(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields.iter_mut() {
                if ["key", "current", "new", "token", "secret", "code", "state"].contains(&name.as_str()) || SECRETS.contains(&name.as_str()) {
                    *value = "(hidden)".into();
                }
                without_secrets(value);
            }
        }
        // Whoever knows the address of a webhook can write there.
        Value::String(text) if text.starts_with("http") => *value = text.split('/').take(3).collect::<Vec<_>>().join("/").into(),
        Value::Array(items) => items.iter_mut().for_each(without_secrets),
        _ => {}
    }
}

/// Where a request came from. Only a proxy on the same machine or network may say that it came from elsewhere.
fn address(parts: &Parts) -> Option<String> {
    let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>()?.0.ip().to_canonical();
    let near = match peer {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    };
    let forwarded = parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()?.rsplit(',').next());
    Some(forwarded.filter(|_| near).map_or_else(|| peer.to_string(), |ip| ip.trim().into()))
}

/// Numbers say little later on, above all when what they stood for is gone.
async fn target(db: &PgPool, path: &str) -> String {
    let mut parts: Vec<String> = path.split('/').map(String::from).collect();
    let sql = match parts[0].as_str() {
        "people" => "SELECT email FROM users WHERE id = $1",
        "teams" => "SELECT name FROM teams WHERE id = $1",
        "rules" => "SELECT COALESCE(NULLIF(value->>'title', ''), value->>'kind') FROM rules WHERE id = $1",
        _ => return path.into(),
    };
    if let Some(id) = parts.get(1).and_then(|id| id.parse::<i64>().ok()) {
        if let Ok(Some(name)) = sqlx::query_scalar(sql).bind(id).fetch_optional(db).await {
            parts[1] = name;
        }
    }
    parts.join("/")
}

/// Writes down every change that was made through the console's API.
pub async fn watch(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let path = parts.extensions.get::<MatchedPath>().map(|p| p.as_str().trim_start_matches("/api/").to_string());
    let Some(path) = path.filter(|p| parts.method != Method::GET && !["preferences", "logout", "try"].contains(&p.as_str())) else {
        return next.run(Request::from_parts(parts, body)).await;
    };
    let Ok(body) = to_bytes(body, 8 * 1024 * 1024).await else {
        return axum::http::StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let me = Me::from_request_parts(&mut parts, &app).await.ok();
    let address = address(&parts);
    let action = format!("{} {path}", parts.method);
    let target = target(&app.store.pool, parts.uri.path().trim_start_matches("/api/")).await;
    let mut details: Value = serde_json::from_slice(&body).unwrap_or(json!({}));
    let reply = next.run(Request::from_parts(parts, Body::from(body))).await;

    let signing_in = path == "login" || path == "accept";
    let who = match (me, details["email"].as_str()) {
        (Some(me), _) if !signing_in => me.email,
        (_, Some(email)) if !email.is_empty() => email.into(),
        _ => "someone with a link".into(),
    };
    without_secrets(&mut details);
    // Failed sign-ins are worth knowing about. Other failures changed nothing.
    if reply.status().is_success() || signing_in {
        if signing_in {
            details["worked"] = reply.status().is_success().into();
        }
        if let Err(error) = add(&app.store.pool, &who, &action, &target, &details, address).await {
            tracing::error!(%error, who, action, "cannot write to the audit log");
        }
    }
    reply
}
