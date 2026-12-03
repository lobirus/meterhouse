//! Lets a company's sign-in service add people, and take access away when they leave (SCIM 2.0).
//!
//! Teams and roles come from the groups in someone's sign-in.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{console::Owner, people, server::App, settings};

const SCHEMAS: &str = "urn:ietf:params:scim:schemas:core:2.0:";
const MESSAGES: &str = "urn:ietf:params:scim:api:messages:2.0:";

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/ServiceProviderConfig", get(about))
        .route("/Groups", get(async || list(0, 1, vec![])))
        .route("/Users", get(find).post(add))
        .route("/Users/{id}", get(one).put(replace).patch(change).delete(remove))
}

struct Problem(StatusCode, String);

impl From<anyhow::Error> for Problem {
    fn from(error: anyhow::Error) -> Self {
        Self(StatusCode::BAD_REQUEST, format!("{error:#}"))
    }
}

impl From<sqlx::Error> for Problem {
    fn from(error: sqlx::Error) -> Self {
        tracing::error!(%error, "cannot change people");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "Meterhouse cannot reach its database".into())
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let mut body = json!({"schemas": [format!("{MESSAGES}Error")], "status": self.0.as_u16().to_string(), "detail": self.1});
        if self.0 == StatusCode::CONFLICT {
            body["scimType"] = "uniqueness".into();
        }
        reply(self.0, body)
    }
}

type Reply = Result<Response, Problem>;

fn reply(status: StatusCode, body: Value) -> Response {
    (status, [(header::CONTENT_TYPE, "application/scim+json")], body.to_string()).into_response()
}

fn list(total: i64, start: i64, found: Vec<Value>) -> Response {
    reply(StatusCode::OK, json!({
        "schemas": [format!("{MESSAGES}ListResponse")],
        "totalResults": total, "startIndex": start, "itemsPerPage": found.len(), "Resources": found,
    }))
}

async fn about() -> Response {
    let no = json!({"supported": false});
    reply(StatusCode::OK, json!({
        "schemas": [format!("{SCHEMAS}ServiceProviderConfig")],
        "patch": {"supported": true}, "filter": {"supported": true, "maxResults": 1000},
        "bulk": no, "changePassword": no, "sort": no, "etag": no,
        "authenticationSchemes": [{"type": "oauthbearertoken", "name": "Meterhouse key", "description": "A key of an administrator that can manage Meterhouse"}],
    }))
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    email: String,
    active: bool,
    created_at: DateTime<Utc>,
}

impl Row {
    fn json(&self) -> Value {
        json!({
            "schemas": [format!("{SCHEMAS}User")], "id": self.id.to_string(), "userName": self.email, "active": self.active,
            "emails": [{"value": self.email, "primary": true}], "meta": {"resourceType": "User", "created": self.created_at},
        })
    }
}

const ROWS: &str = "SELECT id, email, disabled_at IS NULL AS active, created_at FROM users";

async fn row(app: &App, id: &str) -> Result<Row, Problem> {
    let found = sqlx::query_as(&format!("{ROWS} WHERE id = $1")).bind(id.parse().unwrap_or(0_i64)).fetch_optional(&app.store.pool).await?;
    found.ok_or_else(|| Problem(StatusCode::NOT_FOUND, "There is no such person".into()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Search {
    filter: String,
    start_index: i64,
    count: i64,
}

impl Default for Search {
    fn default() -> Self {
        Self { filter: String::new(), start_index: 1, count: 100 }
    }
}

async fn find(State(app): State<Arc<App>>, _: Owner, Query(search): Query<Search>) -> Reply {
    // Services only ever look for one name, as in: userName eq "ana@example.com"
    let name = match search.filter.split('"').collect::<Vec<_>>()[..] {
        [""] => None,
        [test, name, ""] if test.trim().eq_ignore_ascii_case("userName eq") => Some(name.to_lowercase()),
        // Anything else, such as their own number for a person, is not known here.
        _ => return Ok(list(0, 1, vec![])),
    };
    let sql = format!("{ROWS} WHERE $1 IS NULL OR email = $1 ORDER BY id LIMIT $2 OFFSET $3");
    let page = sqlx::query_as(&sql).bind(&name).bind(search.count.clamp(0, 1000)).bind((search.start_index - 1).max(0));
    let rows: Vec<Row> = page.fetch_all(&app.store.pool).await?;
    let total = sqlx::query_scalar("SELECT count(*) FROM users WHERE $1 IS NULL OR email = $1").bind(&name).fetch_one(&app.store.pool).await?;
    Ok(list(total, search.start_index.max(1), rows.iter().map(Row::json).collect()))
}

async fn one(State(app): State<Arc<App>>, _: Owner, Path(id): Path<String>) -> Reply {
    Ok(reply(StatusCode::OK, row(&app, &id).await?.json()))
}

fn email(body: &Value) -> Option<String> {
    let emails = body["emails"].as_array().into_iter().flatten().map(|e| &e["value"]);
    let found = [&body["userName"]].into_iter().chain(emails).filter_map(Value::as_str).find(|name| name.contains('@'));
    found.map(|name| name.trim().to_lowercase())
}

async fn add(State(app): State<Arc<App>>, _: Owner, Json(body): Json<Value>) -> Reply {
    let email = email(&body).ok_or_else(|| Problem(StatusCode::BAD_REQUEST, "userName must be an email address".into()))?;
    if people::find(&app.store.pool, &email).await?.is_some() {
        return Err(Problem(StatusCode::CONFLICT, format!("{email} already has an account")));
    }
    let id = people::add(&app.store.pool, &email).await?;
    if body["active"] == false {
        people::set_disabled(&app.store.pool, id, true).await?;
    }
    Ok(reply(StatusCode::CREATED, row(&app, &id.to_string()).await?.json()))
}

/// Applies what is different.
async fn save(app: &App, owner: &Owner, id: &str, new: &Value) -> Reply {
    let old = row(app, id).await?;
    if let Some(email) = email(new).filter(|e| *e != old.email) {
        if people::find(&app.store.pool, &email).await?.is_some() {
            return Err(Problem(StatusCode::CONFLICT, format!("{email} already has an account")));
        }
        sqlx::query("UPDATE users SET email = $1 WHERE id = $2").bind(&email).bind(old.id).execute(&app.store.pool).await?;
        settings::rename_in_rules(app, &format!("person:{}", old.email), &format!("person:{email}")).await?;
    }
    // Some services send it as text.
    let active = new["active"].as_bool().or_else(|| new["active"].as_str()?.to_lowercase().parse().ok());
    if let Some(active) = active.filter(|a| *a != old.active) {
        if old.id == owner.0.id {
            return Err(Problem(StatusCode::FORBIDDEN, "This key belongs to the person it would disable".into()));
        }
        people::set_disabled(&app.store.pool, old.id, !active).await?;
    }
    Ok(reply(StatusCode::OK, row(app, id).await?.json()))
}

async fn replace(State(app): State<Arc<App>>, owner: Owner, Path(id): Path<String>, Json(body): Json<Value>) -> Reply {
    save(&app, &owner, &id, &body).await
}

async fn change(State(app): State<Arc<App>>, owner: Owner, Path(id): Path<String>, Json(body): Json<Value>) -> Reply {
    let mut new = json!({});
    for operation in body["Operations"].as_array().into_iter().flatten() {
        match (operation["path"].as_str(), &operation["value"]) {
            (Some(path), value) => new[path] = value.clone(),
            (None, Value::Object(values)) => new.as_object_mut().expect("it is an object").extend(values.clone()),
            _ => {}
        }
    }
    save(&app, &owner, &id, &new).await
}

/// Their usage stays, so the account does too.
async fn remove(State(app): State<Arc<App>>, owner: Owner, Path(id): Path<String>) -> Reply {
    save(&app, &owner, &id, &json!({"active": false})).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
