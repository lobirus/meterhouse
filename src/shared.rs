//! Settings and secrets that several servers share, kept in Vault, OpenBao, Consul or etcd.
//!
//! They have the names they have in `secrets.env`. One named `meterhouse.toml` holds settings.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use reqwest::{Client, RequestBuilder, Url};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::config::Secrets;

pub type Pairs = HashMap<String, String>;

/// What was found last, and when.
static LAST: Mutex<Option<(Instant, Pairs)>> = Mutex::const_new(None);

/// From the last sign-in to Vault, which keeps every token for weeks.
static VAULT: Mutex<Option<String>> = Mutex::const_new(None);

/// `local` says where to look.
pub async fn read(local: &Secrets) -> Result<Pairs> {
    if ["VAULT_URL", "CONSUL_URL", "ETCD_URL"].iter().all(|name| local.get(name).is_none()) {
        return Ok(Pairs::new());
    }
    let mut last = LAST.lock().await;
    if let Some((_, pairs)) = last.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(20)) {
        return Ok(pairs.clone());
    }
    let pairs = match (all(local).await, last.as_ref()) {
        (Ok(pairs), _) => pairs,
        // Everything keeps working while the store is down.
        (Err(error), Some((_, old))) => {
            tracing::error!(error = format!("{error:#}"), "still using the shared secrets from before");
            old.clone()
        }
        (Err(error), None) => return Err(error),
    };
    *last = Some((Instant::now(), pairs.clone()));
    Ok(pairs)
}

async fn all(local: &Secrets) -> Result<Pairs> {
    let http = Client::builder().timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none()).build()?;
    let mut pairs = Pairs::new();
    if let Some(url) = local.get("CONSUL_URL") {
        pairs.extend(consul(&http, &url, local).await.context("cannot read Consul")?);
    }
    if let Some(url) = local.get("ETCD_URL") {
        pairs.extend(etcd(&http, &url, local).await.context("cannot read etcd")?);
    }
    if let Some(url) = local.get("VAULT_URL") {
        pairs.extend(vault(&http, &url, local).await.context("cannot read Vault")?);
    }
    Ok(pairs)
}

async fn ask(request: RequestBuilder) -> Result<Value> {
    let reply = request.send().await?;
    ensure!(reply.status().is_success(), "it answered with status {}", reply.status());
    Ok(reply.json().await?)
}

/// `https://vault:8200/v1/secret/data/meterhouse`
async fn vault(http: &Client, url: &str, local: &Secrets) -> Result<Pairs> {
    let (server, _) = url.split_once("/v1/").context("VAULT_URL needs the whole path, such as https://vault:8200/v1/secret/data/meterhouse")?;
    let space = |request: RequestBuilder| match local.get("VAULT_NAMESPACE") {
        Some(space) => request.header("x-vault-namespace", space),
        None => request,
    };
    let login = match (local.get("VAULT_ROLE_ID"), local.get("VAULT_KUBERNETES_ROLE")) {
        (Some(role), _) => Some(("approle", json!({"role_id": role, "secret_id": local.get("VAULT_SECRET_ID")}))),
        (_, Some(role)) => {
            let token = std::fs::read_to_string("/var/run/secrets/kubernetes.io/serviceaccount/token")?;
            Some(("kubernetes", json!({"role": role, "jwt": token.trim()})))
        }
        _ => None,
    };
    let read = async |token: &str| ask(space(http.get(url).header("x-vault-token", token))).await;
    let reply = match login {
        Some((way, who)) => {
            let mut token = VAULT.lock().await;
            let known = match token.as_deref() {
                Some(token) => read(token).await.ok(),
                None => None,
            };
            match known {
                Some(reply) => reply,
                None => {
                    let reply = ask(space(http.post(format!("{server}/v1/auth/{way}/login")).json(&who))).await.context("sign-in failed")?;
                    let new = reply["auth"]["client_token"].as_str().context("sign-in failed")?;
                    *token = Some(new.into());
                    read(new).await?
                }
            }
        }
        None => read(&local.get("VAULT_TOKEN").context("VAULT_TOKEN is missing")?).await?,
    };
    // Newer ones keep versions, and have the values one level deeper.
    let data = if reply["data"]["metadata"].is_object() { &reply["data"]["data"] } else { &reply["data"] };
    let pairs = data.as_object().context("there is nothing")?.iter();
    Ok(pairs.map(|(name, value)| (name.clone(), value.as_str().map_or_else(|| value.to_string(), String::from))).collect())
}

/// Values travel encoded. Their names come after the folder.
fn decode(items: &Value, key: impl Fn(&Value) -> Option<String>, value: &str) -> Result<Pairs> {
    let mut pairs = Pairs::new();
    for item in items.as_array().into_iter().flatten() {
        let name = key(item).and_then(|k| k.rsplit('/').next().map(String::from)).unwrap_or_default();
        let text = String::from_utf8(BASE64.decode(item[value].as_str().unwrap_or_default())?)?;
        pairs.insert(name, text);
    }
    if pairs.is_empty() {
        bail!("there is nothing");
    }
    Ok(pairs)
}

/// `http://consul:8500/v1/kv/meterhouse`
async fn consul(http: &Client, url: &str, local: &Secrets) -> Result<Pairs> {
    let mut request = http.get(format!("{}/?recurse=true", url.trim_end_matches('/')));
    if let Some(token) = local.get("CONSUL_TOKEN") {
        request = request.header("x-consul-token", token);
    }
    decode(&ask(request).await?, |item| item["Key"].as_str().map(String::from), "Value")
}

/// `http://etcd:2379/meterhouse`, for keys such as `/meterhouse/OPENAI_API_KEY`
async fn etcd(http: &Client, url: &str, local: &Secrets) -> Result<Pairs> {
    let mut url = Url::parse(url)?;
    let folder = format!("{}/", url.path().trim_end_matches('/'));
    // Everything that starts with the folder. A zero comes right after a slash.
    let until = format!("{}0", folder.trim_end_matches('/'));
    url.set_path("/v3/kv/range");
    let mut request = http.post(url.clone()).json(&json!({"key": BASE64.encode(&folder), "range_end": BASE64.encode(until)}));
    if let Some(name) = local.get("ETCD_USER") {
        url.set_path("/v3/auth/authenticate");
        let reply = ask(http.post(url).json(&json!({"name": name, "password": local.get("ETCD_PASSWORD")}))).await.context("sign-in failed")?;
        request = request.header("authorization", reply["token"].as_str().unwrap_or_default());
    }
    let reply = ask(request).await?;
    let key = |item: &Value| String::from_utf8(BASE64.decode(item["key"].as_str()?).ok()?).ok();
    decode(&reply["kvs"], key, "value")
}
