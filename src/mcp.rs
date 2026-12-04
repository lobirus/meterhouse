//! One address for the tools of all MCP servers, with the keys, rules and records that models have.

use std::{collections::HashMap, convert::Infallible, sync::{Arc, Mutex}, time::Duration};

use axum::{
    Json,
    body::{Body, Bytes},
    http::{HeaderMap, HeaderName, HeaderValue, Request, StatusCode, header},
    response::{IntoResponse, Response, Sse, sse::{Event, KeepAlive}},
};
use futures_util::{future::join_all, stream};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{
    accounts,
    config::{Config, Provider},
    console,
    guard::{self, Act},
    proxy::{Call, Token, new_record, secrets},
    routing::provider,
    rules::{self, Rule, TOOLS, What},
    server::{Api, App, authenticate, error, key},
    sign_in as account,
    sse,
    store::{Caller, Outcome, hash},
};

const VERSION: &str = "2025-06-18";
/// Between the server and the tool, where the tools of several servers are together.
const BETWEEN: &str = "__";
/// The server with Meterhouse's own tool.
const OWN: &str = "meterhouse";

/// Sessions with MCP servers, by server and by who we are there.
pub type Sessions = Mutex<HashMap<String, String>>;

/// `only` is the server whose own address the request came to.
pub async fn handle(app: Arc<App>, only: Option<String>, headers: HeaderMap, body: Bytes) -> Response {
    let caller = match authenticate(&app, &headers).await {
        Ok(caller) => caller,
        Err((status, message)) => return error(Api::Tools, status, &message),
    };
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        return error(Api::Tools, StatusCode::BAD_REQUEST, "The request body is not JSON");
    };
    let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let is_call = message["method"] == "tools/call";
    let streams = headers.get(header::ACCEPT).is_some_and(|a| a.to_str().is_ok_and(|a| a.contains("text/event-stream")));
    // A separate task, so the call is still recorded when the client hangs up.
    let work = tokio::spawn(async move {
        let reply = match answer(&app, &caller, &headers, only.as_deref(), &message).await {
            Ok(result) => json!({"result": result}),
            Err((code, problem)) => json!({"error": {"code": code, "message": problem}}),
        };
        let mut whole = json!({"jsonrpc": "2.0", "id": id});
        whole.as_object_mut().expect("it is an object").extend(reply.as_object().cloned().unwrap_or_default());
        whole
    });
    if !(is_call && streams) {
        return match work.await {
            Ok(reply) => Json(reply).into_response(),
            Err(_) => error(Api::Tools, StatusCode::INTERNAL_SERVER_ERROR, "Meterhouse failed on this request"),
        };
    }
    // Tools can take minutes, and proxies in between close silent connections.
    let event = stream::once(async { Ok::<_, Infallible>(Event::default().data(work.await.unwrap_or_default().to_string())) });
    Sse::new(event).keep_alive(KeepAlive::default()).into_response()
}

type Problem = (i64, String);

async fn answer(app: &Arc<App>, caller: &Caller, headers: &HeaderMap, only: Option<&str>, message: &Value) -> Result<Value, Problem> {
    let params = &message["params"];
    match message["method"].as_str().unwrap_or_default() {
        "initialize" => Ok(json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or(VERSION),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "meterhouse", "version": env!("CARGO_PKG_VERSION")},
        })),
        "ping" => Ok(json!({})),
        "tools/list" if only == Some(OWN) => Ok(json!({"tools": [own_tool()]})),
        "tools/list" => {
            let config = app.config();
            if let Some(name) = only {
                server(&config, name).map_err(|e| (-32602, e))?;
            }
            let rules: Vec<&Rule> = config.rules.iter().filter(|r| r.is_for(caller)).collect();
            let mut tools = vec![];
            for (name, found) in all(app, &config, caller.user_id, headers, only).await {
                match found {
                    Ok(found) => tools.extend(found.into_iter().filter_map(|mut tool| {
                        let title = tool["name"].as_str()?.to_string();
                        if !rules::allowed(&rules, &format!("{TOOLS}{name}/{title}"), &(name.clone(), title.clone())) {
                            return None;
                        }
                        if only.is_none() {
                            tool["name"] = format!("{name}{BETWEEN}{title}").into();
                        }
                        Some(tool)
                    })),
                    Err(problem) if only.is_some() => return Err((-32603, problem)),
                    // Not everyone signs in everywhere.
                    Err(_) if accounts::is_own(&config.providers[&name]) => {}
                    // The others still work.
                    Err(problem) => tracing::warn!(server = name, problem, "no tools"),
                }
            }
            Ok(json!({"tools": tools}))
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
            let result = match only {
                Some(OWN) => manage(app, headers, &arguments).await,
                Some(only) => call(app, caller, headers, only, name, arguments).await,
                None => match name.split_once(BETWEEN) {
                    Some((server, tool)) => call(app, caller, headers, server, tool, arguments).await,
                    None => Err(format!("there is no tool named {name:?}")),
                },
            };
            // The agent reads what went wrong, and can tell the person.
            Ok(result.unwrap_or_else(|problem| json!({"content": [{"type": "text", "text": problem}], "isError": true})))
        }
        _ => Err((-32601, "Meterhouse only offers tools".into())),
    }
}

pub fn is_server(provider: &Provider) -> bool {
    provider.endpoints.contains_key(&Api::Tools)
}

fn server<'a>(config: &'a Config, name: &str) -> Result<&'a Provider, String> {
    provider(config, name).ok().filter(|p| is_server(p)).ok_or_else(|| format!("there is no MCP server named {name:?}, or it is off"))
}

/// The tools of every server, or of one.
pub async fn all(app: &App, config: &Config, user: i64, headers: &HeaderMap, only: Option<&str>) -> Vec<(String, Result<Vec<Value>, String>)> {
    let servers = config.providers.iter().filter(|(name, p)| is_server(p) && p.problem().is_none() && only.is_none_or(|o| o == *name));
    join_all(servers.map(|(name, provider)| async move {
        let tools = async {
            let key = sign_in(app, name, provider, user, headers).await?;
            let mut tools = vec![];
            let mut params = json!({});
            // Long lists come in pages.
            for _ in 0..50 {
                let page = ask(app, name, provider, user, &key, "tools/list", &params).await?;
                tools.extend(page["tools"].as_array().cloned().unwrap_or_default());
                match &page["nextCursor"] {
                    Value::String(next) => params = json!({"cursor": next}),
                    _ => break,
                }
            }
            Ok(tools)
        };
        let late = |_| Err(format!("{name} did not answer in time"));
        (name.clone(), tokio::time::timeout(Duration::from_secs(15), tools).await.unwrap_or_else(late))
    }))
    .await
}

async fn call(app: &Arc<App>, caller: &Caller, headers: &HeaderMap, name: &str, tool: &str, mut arguments: Value) -> Result<Value, String> {
    let config = app.config();
    let provider = server(&config, name)?;
    let key = sign_in(app, name, provider, caller.user_id, headers).await?;
    let asked = format!("{TOOLS}{name}/{tool}");
    let target = (name.to_string(), tool.to_string());
    let record = new_record(caller.clone(), Api::Tools, headers, &asked, target.clone(), provider.billing);
    let mut call = Call::new(app.clone(), Api::Tools, record);

    let rules: Vec<&Rule> = config.rules.iter().filter(|r| r.is_for(caller)).collect();
    if !rules::allowed(&rules, &asked, &target) {
        call.refuse(StatusCode::FORBIDDEN, "not allowed", "");
        return Err(format!("You may not use {name}/{tool}. Ask an administrator for access"));
    }
    let mut body: Bytes = json!({"input": texts(&mut arguments)}).to_string().into();
    for rule in rules.iter().filter(|r| r.covers(&asked, &target)) {
        match &rule.what {
            What::Guard(guard) => {
                if let Err((status, problem)) = call.check(&rule.title, guard, &mut body).await {
                    call.refuse(status, "guardrail", "");
                    return Err(problem);
                }
            }
            What::Keep(keep) => call.keep_days = call.keep_days.max(Some(keep.days)),
            _ => {}
        }
    }
    let checked: Value = serde_json::from_slice(&body).expect("hiding words keeps JSON valid");
    put_back(&mut arguments, &checked["input"]);
    match app.meters.check(&app.store.pool, &config.time_zone, &rules, caller, &asked, &target).await {
        Ok(None) => {}
        Ok(Some(reached)) => {
            call.refuse(StatusCode::TOO_MANY_REQUESTS, "limit", "");
            return Err(reached.message);
        }
        Err(_) => return Err("Meterhouse cannot reach its database".into()),
    }
    call.running = Some(app.meters.start(&rules, caller, &asked, &target));
    call.record.attempts = 1;

    let sent = json!({"name": tool, "arguments": arguments});
    let mut result = match ask(app, name, provider, caller.user_id, &key, "tools/call", &sent).await {
        Ok(result) => result,
        Err(problem) => {
            call.refuse(StatusCode::BAD_GATEWAY, "tool failed", "");
            return Err(problem);
        }
    };
    let received = result.to_string();
    for (title, guard) in std::mem::take(&mut call.guards) {
        let mut parts = texts(&mut result);
        let found = guard::look(&guard, &mut parts, &mut call.hidden.clone());
        if !found.is_empty() {
            call.acted(&title);
        }
        match guard.then {
            _ if found.is_empty() => {}
            Act::Hide => put_back(&mut result, &parts),
            Act::Note => call.note(&found),
            Act::Stop => {
                call.refuse(StatusCode::BAD_REQUEST, "guardrail", "");
                return Err("The answer contains something that is not allowed".into());
            }
        }
    }
    let mut parts = texts(&mut result);
    call.hidden.restore_all(&mut parts);
    put_back(&mut result, &parts);
    call.record.status = 200;
    let failed = result["isError"] == true;
    call.record.outcome = if failed { Outcome::Error } else { Outcome::Ok };
    call.record.error = failed.then(|| "tool failed".into());
    call.finish(sent.to_string().into(), received.into());
    Ok(result)
}

/// Goes through every text, number and name. In arguments, each of them can hold anything.
fn each(value: &mut Value, change: &mut impl FnMut(String) -> Option<String>) {
    match value {
        Value::String(text) => *value = change(text.clone()).unwrap_or_else(|| text.clone()).into(),
        Value::Number(number) => {
            if let Some(text) = change(number.to_string()) {
                *value = text.into();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| each(v, change)),
        Value::Object(fields) => {
            for (name, mut value) in std::mem::take(fields) {
                let name = change(name.clone()).unwrap_or(name);
                each(&mut value, change);
                fields.insert(name, value);
            }
        }
        _ => {}
    }
}

fn texts(value: &mut Value) -> Value {
    let mut found = vec![];
    each(value, &mut |text| {
        found.push(Value::String(text));
        None
    });
    found.into()
}

/// Puts changed texts where `texts` found them.
fn put_back(value: &mut Value, texts: &Value) {
    let mut texts = texts.as_array().into_iter().flatten();
    each(value, &mut |old| texts.next()?.as_str().filter(|new| *new != old).map(String::from));
}

type Key = Option<(HeaderName, HeaderValue)>;

/// People can send their own sign-in to a server, such as `x-mcp-github-authorization`.
/// Otherwise it is the one they saved, or the one that everyone shares.
async fn sign_in(app: &App, name: &str, provider: &Provider, user: i64, headers: &HeaderMap) -> Result<Key, String> {
    if let Some(own) = headers.get(format!("x-mcp-{name}-authorization")) {
        return Ok(Some((header::AUTHORIZATION, own.clone())));
    }
    let token = account::token(app, user, name, provider).await.map_err(|(_, problem)| problem)?;
    let keys = secrets(provider, Token::Saved(token)).map_err(|(_, problem)| problem)?;
    Ok(keys.map(|(name, keys)| (name, keys[user as usize % keys.len()].clone())))
}

/// Asks a server something, in the session we have with it.
async fn ask(app: &App, name: &str, provider: &Provider, user: i64, key: &Key, method: &str, params: &Value) -> Result<Value, String> {
    let who = key.as_ref().map_or(vec![], |(_, key)| hash(&String::from_utf8_lossy(key.as_bytes())).to_vec());
    let id = format!("{name} {user} {} {who:?}", provider.base_url);
    let known = app.sessions.lock().unwrap().get(&id).cloned();
    if let Some(session) = known {
        match send(app, provider, key, Some(&session), method, params).await {
            // The session is over.
            Err((400 | 404, _)) => {}
            reply => return reply.map(|(result, _)| result).map_err(|(_, problem)| format!("{name}: {problem}")),
        }
    }
    let hello = json!({"protocolVersion": VERSION, "capabilities": {}, "clientInfo": {"name": "meterhouse", "version": env!("CARGO_PKG_VERSION")}});
    let reply = async {
        let (_, session) = send(app, provider, key, None, "initialize", &hello).await?;
        let session = session.unwrap_or_default();
        send(app, provider, key, Some(&session), "notifications/initialized", &Value::Null).await?;
        {
            let mut sessions = app.sessions.lock().unwrap();
            // People's own sign-ins change all the time.
            if sessions.len() > 10_000 {
                sessions.clear();
            }
            sessions.insert(id, session.clone());
        }
        send(app, provider, key, Some(&session), method, params).await
    };
    reply.await.map(|(result, _)| result).map_err(|(_, problem)| format!("{name}: {problem}"))
}

/// Sends one message. Returns the result, and the session if it starts one.
async fn send(app: &App, provider: &Provider, key: &Key, session: Option<&str>, method: &str, params: &Value) -> Result<(Value, Option<String>), (u16, String)> {
    const SESSION: &str = "mcp-session-id";
    let mut message = json!({"jsonrpc": "2.0", "method": method});
    let notice = method.starts_with("notifications/");
    if !notice {
        message["id"] = 1.into();
        message["params"] = params.clone();
    }
    let mut request = app.http.post(&provider.base_url).json(&message).header(header::ACCEPT, "application/json, text/event-stream");
    if let Some(session) = session {
        request = request.header("mcp-protocol-version", VERSION);
        request = if session.is_empty() { request } else { request.header(SESSION, session) };
    }
    if let Some((name, value)) = key {
        request = request.header(name, value);
    }
    let lost = |e: reqwest::Error| (0, e.without_url().to_string());
    let mut reply = request.send().await.map_err(lost)?;
    let status = reply.status();
    let started = reply.headers().get(SESSION).and_then(|v| v.to_str().ok()).map(String::from);
    if !status.is_success() {
        return Err((status.as_u16(), format!("the server answered with {status}")));
    }
    if notice {
        return Ok((Value::Null, started));
    }
    let stream = reply.headers().get(header::CONTENT_TYPE).is_some_and(|v| v.as_bytes().starts_with(b"text/event-stream"));
    let result = |message: Value| match message.get("result") {
        Some(result) => Ok((result.clone(), started.clone())),
        None => Err((200, message["error"]["message"].as_str().unwrap_or("the server gave no result").to_string())),
    };
    if !stream {
        return result(reply.json().await.map_err(lost)?);
    }
    let mut parser = sse::Parser::default();
    loop {
        let chunk = reply.chunk().await.map_err(lost)?;
        let events = match &chunk {
            Some(chunk) => parser.feed(chunk),
            None => parser.finish().into_iter().collect(),
        };
        // Progress and other news come first.
        let found = events.iter().filter_map(|e| serde_json::from_str::<Value>(&e.data).ok()).find(|m| m["id"] == 1 && m.get("method").is_none());
        match found {
            Some(message) => return result(message),
            None if chunk.is_none() => return Err((200, "the server stopped before finishing its answer".into())),
            None => {}
        }
    }
}

fn own_tool() -> Value {
    json!({
        "name": "api",
        "description": concat!("Calls Meterhouse's own API, as the person whose key this is.\n\n", include_str!("../docs/api.md")),
        "inputSchema": {
            "type": "object",
            "properties": {
                "method": {"type": "string", "enum": ["GET", "POST", "PUT", "DELETE"]},
                "path": {"type": "string", "description": "Such as /api/usage?by=model"},
                "body": {"type": "object"},
            },
            "required": ["method", "path"],
        },
    })
}

async fn manage(app: &Arc<App>, headers: &HeaderMap, arguments: &Value) -> Result<Value, String> {
    let path = arguments["path"].as_str().filter(|p| p.starts_with("/api/")).ok_or("the path must start with /api/")?;
    let request = Request::builder()
        .method(arguments["method"].as_str().unwrap_or("GET"))
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {}", key(headers).unwrap_or_default()))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(arguments.get("body").map(Value::to_string).unwrap_or_default()))
        .map_err(|e| e.to_string())?;
    let reply = console::router(app).with_state(app.clone()).oneshot(request).await.unwrap_or_else(|never| match never {});
    let status = reply.status();
    let body = axum::body::to_bytes(reply.into_body(), 4 * 1024 * 1024).await.map_err(|_| "The answer is too long. Ask for less")?;
    let text = match status {
        StatusCode::UNAUTHORIZED => "This key cannot manage Meterhouse. Create one that can, on the Keys page".into(),
        _ => String::from_utf8_lossy(&body).into_owned(),
    };
    Ok(json!({"content": [{"type": "text", "text": text}], "isError": !status.is_success()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_of_arguments_can_be_hidden() {
        let mut arguments = json!({"card": 4242424242424242_i64, "name": "a@b.com", "a@b.com": [1, "x\n\"y\""], "id": "a@b.com"});
        let original = arguments.clone();
        let mut parts = texts(&mut arguments);
        assert_eq!(arguments, original);
        let guard = guard::Guard { find: vec![guard::Find::Card, guard::Find::Email], ..Default::default() };
        let mut hidden = guard::Hidden::default();
        guard::look(&guard, &mut parts, &mut hidden);
        put_back(&mut arguments, &parts);
        assert_eq!(arguments, json!({"card": "[CARD_1]", "name": "[EMAIL_1]", "[EMAIL_1]": [1, "x\n\"y\""], "id": "[EMAIL_1]"}));
    }
}
