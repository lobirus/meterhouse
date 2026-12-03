//! Access to Google Cloud with the key of a service account.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as BASE64},
};
use chrono::Utc;
use reqwest::{Client, Url};
use ring::{rand::SystemRandom, signature};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::Mutex;

use crate::store::hash;

#[derive(Deserialize)]
struct Account {
    client_email: String,
    private_key: String,
    token_uri: String,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    expires_in: u64,
}

/// By service account. They last an hour.
type Tokens = HashMap<Vec<u8>, (String, Instant)>;

static TOKENS: Mutex<Option<Tokens>> = Mutex::const_new(None);

pub async fn token(http: &Client, key: &str) -> Result<String> {
    let mut tokens = TOKENS.lock().await;
    let tokens = tokens.get_or_insert_default();
    let name = hash(key);
    if let Some((token, _)) = tokens.get(&name).filter(|(_, until)| *until > Instant::now()) {
        return Ok(token.clone());
    }
    let account: Account = serde_json::from_str(key).context("the key must be the JSON file of a service account")?;
    let form = [("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", &request(&account)?)];
    let body = Url::parse_with_params("http://x", form)?.query().unwrap_or_default().to_string();
    let request = http.post(&account.token_uri).header("content-type", "application/x-www-form-urlencoded").body(body);
    let reply = request.timeout(Duration::from_secs(20)).send().await?.error_for_status()?;
    let token: Token = reply.json().await?;
    let until = Instant::now() + Duration::from_secs(token.expires_in.saturating_sub(120));
    tokens.insert(name, (token.access_token.clone(), until));
    Ok(token.access_token)
}

/// Says who asks, signed with the account's key.
fn request(account: &Account) -> Result<String> {
    let now = Utc::now().timestamp();
    let claims = json!({
        "iss": account.client_email, "aud": account.token_uri, "iat": now, "exp": now + 3600,
        "scope": "https://www.googleapis.com/auth/cloud-platform",
    });
    let text = format!("{}.{}", BASE64.encode(r#"{"alg":"RS256","typ":"JWT"}"#), BASE64.encode(claims.to_string()));
    let pem: String = account.private_key.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect();
    let key = signature::RsaKeyPair::from_pkcs8(&STANDARD.decode(pem)?).ok().context("the service account's private key is damaged")?;
    let mut signed = vec![0; key.public().modulus_len()];
    key.sign(&signature::RSA_PKCS1_SHA256, &SystemRandom::new(), text.as_bytes(), &mut signed).ok().context("cannot sign")?;
    Ok(format!("{text}.{}", BASE64.encode(signed)))
}
