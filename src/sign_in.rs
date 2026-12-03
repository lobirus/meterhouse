//! Browser sign-in, so people can use their own subscription without an API key.
//!
//! This is OAuth device sign-in (RFC 8628) as OpenCode Console runs it.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use axum::http::StatusCode;
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    accounts::{self, Client},
    config::{Auth, Provider},
    google,
    server::App,
    store::Store,
};

/// The name people see when they approve the sign-in.
const CLIENT: &str = "meterhouse";
const FIND: &str = "SELECT access_token, refresh_token, renew_at, client FROM sign_ins WHERE user_id = $1 AND provider = $2";

#[derive(sqlx::FromRow)]
struct Saved {
    access_token: Vec<u8>,
    refresh_token: Vec<u8>,
    renew_at: DateTime<Utc>,
    client: Option<Vec<u8>>,
}

#[derive(Deserialize)]
pub struct Tokens {
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default = "years")]
    expires_in: i64,
}

/// Some tokens work until they are taken back.
fn years() -> i64 {
    10 * 365 * 24 * 3600
}

/// A sign-in that waits for approval in the browser.
pub struct Pending {
    pub link: String,
    pub code: String,
    device_code: String,
    wait: Duration,
    expires_in: Duration,
}

/// A provider that people sign in to, with the address it does that at.
pub struct Account<'a> {
    pub name: &'a str,
    pub provider: &'a Provider,
    base: &'a str,
}

impl<'a> Account<'a> {
    pub fn new(name: &'a str, provider: &'a Provider) -> Result<Self> {
        match (provider.auth, &provider.sign_in_url, provider.problem()) {
            _ if accounts::is_own(provider) => bail!("sign in to {} on the Tools page of the console", provider.title),
            (Auth::SignIn, Some(base), None) => Ok(Self { name, provider, base }),
            (Auth::SignIn, _, Some(problem)) => bail!("{} is not available: {problem}", provider.title),
            _ => bail!("{} does not use a Meterhouse sign-in", provider.title),
        }
    }

    pub async fn start(&self, http: &reqwest::Client) -> Result<Pending> {
        #[derive(Deserialize)]
        struct Code {
            device_code: String,
            user_code: String,
            verification_uri_complete: String,
            expires_in: u64,
            interval: u64,
        }
        let url = format!("{}/device/code", self.base);
        let (status, body) = post(http, &url, json!({"supports_org_scope": true})).await?;
        let code: Code = serde_json::from_value(body).map_err(|_| anyhow!("the sign-in page answered {status}"))?;
        let site = reqwest::Url::parse(self.base)?;
        let link = site.join(&code.verification_uri_complete)?;
        if link.origin() != site.origin() {
            bail!("the sign-in link leads to another site: {link}");
        }
        Ok(Pending {
            link: link.into(),
            code: code.user_code,
            device_code: code.device_code,
            wait: Duration::from_secs(code.interval),
            expires_in: Duration::from_secs(code.expires_in),
        })
    }

    /// Waits for the approval and saves the sign-in.
    pub async fn finish(&self, http: &reqwest::Client, store: &Store, user: i64, pending: Pending) -> Result<()> {
        let grant = json!({
            "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
            "device_code": pending.device_code,
        });
        let mut wait = pending.wait;
        let deadline = tokio::time::Instant::now() + pending.expires_in;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(wait).await;
            let tokens = match tokens(http, self.base, grant.clone()).await? {
                Ok(tokens) => tokens,
                Err(reason) => match reason.as_str() {
                    "authorization_pending" => continue,
                    "slow_down" => {
                        wait += Duration::from_secs(5);
                        continue;
                    }
                    "access_denied" => bail!("the sign-in was denied"),
                    "expired_token" => break,
                    _ => bail!("the sign-in failed: {reason}"),
                },
            };
            // Signing in works for any account, also one without the subscription.
            if let Err(error) = self.limits(http, &tokens.access_token).await {
                let _ = self.revoke(http, &tokens.refresh_token).await;
                return Err(error);
            }
            return save(&store.pool, store, user, self.name, &tokens, None).await;
        }
        bail!("the code ran out before it was approved")
    }

    /// How much of the subscription is used, as the provider reports it. Fails if the account has none.
    pub async fn limits(&self, http: &reqwest::Client, token: &str) -> Result<Value> {
        let Some(path) = &self.provider.limits_url else { return Ok(Value::Null) };
        let request = http.get(self.provider.url(path)).timeout(Duration::from_secs(15)).bearer_auth(token);
        let Ok(reply) = request.send().await else { return Ok(Value::Null) };
        let refused = matches!(reply.status().as_u16(), 401..=403);
        let body: Value = reply.json().await.unwrap_or_default();
        match refused {
            true => bail!("{}", body["error"]["message"].as_str().unwrap_or("this account was refused")),
            false => Ok(body["usage"].clone()),
        }
    }

    /// Forgets the sign-in here and ends it at the provider. False if there was none.
    pub async fn end(&self, http: &reqwest::Client, store: &Store, user: i64) -> Result<bool> {
        let delete = "DELETE FROM sign_ins WHERE user_id = $1 AND provider = $2 RETURNING refresh_token";
        let token: Option<Vec<u8>> =
            sqlx::query_scalar(delete).bind(user).bind(self.name).fetch_optional(&store.pool).await?;
        let Some(token) = token else { return Ok(false) };
        let token = store.seal.open(&token)?;
        self.revoke(http, &token).await.context("signed out here, but the provider could not be told")?;
        Ok(true)
    }

    async fn revoke(&self, http: &reqwest::Client, refresh_token: &str) -> reqwest::Result<()> {
        let body = json!({"token": refresh_token, "token_type_hint": "refresh_token", "client_id": CLIENT});
        let request = http.post(format!("{}/oauth/revoke", self.base)).timeout(Duration::from_secs(15)).json(&body);
        request.send().await?.error_for_status().map(|_| ())
    }
}

async fn post(http: &reqwest::Client, url: &str, mut body: Value) -> Result<(StatusCode, Value)> {
    body["client_id"] = CLIENT.into();
    let agent = concat!("meterhouse/", env!("CARGO_PKG_VERSION"));
    let request = http.post(url).header("user-agent", agent).timeout(Duration::from_secs(15)).json(&body);
    let reply = request.send().await?;
    Ok((reply.status(), reply.json().await.context("unexpected answer from the sign-in page")?))
}

/// The inner error is the server's reason, such as `authorization_pending`.
async fn tokens(http: &reqwest::Client, base: &str, grant: Value) -> Result<Result<Tokens, String>> {
    let (status, body) = post(http, &format!("{base}/device/token"), grant).await?;
    read(status, body)
}

pub fn read(status: StatusCode, body: Value) -> Result<Result<Tokens, String>> {
    if let Some(reason) = body["error"].as_str() {
        return Ok(Err(reason.into()));
    }
    // The parser's own message could quote a token.
    let tokens = serde_json::from_value(body).map_err(|_| anyhow!("the sign-in page answered {status}"))?;
    Ok(Ok(tokens))
}

pub async fn save(
    db: impl sqlx::PgExecutor<'_>,
    store: &Store,
    user: i64,
    name: &str,
    t: &Tokens,
    client: Option<&Client>,
) -> Result<()> {
    // Renewed a little early, so a token never runs out on its way to the provider.
    let renew_at = Utc::now() + TimeDelta::seconds(t.expires_in - (t.expires_in / 2).min(300));
    sqlx::query(
        "INSERT INTO sign_ins (user_id, provider, access_token, refresh_token, renew_at, client) VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (user_id, provider) DO UPDATE SET access_token = excluded.access_token,
            refresh_token = excluded.refresh_token, renew_at = excluded.renew_at, client = excluded.client",
    )
    .bind(user)
    .bind(name)
    .bind(store.seal.close(&t.access_token))
    .bind(store.seal.close(&t.refresh_token))
    .bind(renew_at)
    .bind(client.map(serde_json::to_string).transpose()?.map(|c| store.seal.close(&c)))
    .execute(db)
    .await?;
    Ok(())
}

/// The caller's own token, for providers that people sign in to.
pub async fn token(
    app: &App,
    user: i64,
    name: &str,
    provider: &Provider,
) -> Result<Option<String>, (StatusCode, String)> {
    if let (Auth::Google, Some(key)) = (provider.auth, &provider.key) {
        return google::token(&app.http, key).await.map(Some).map_err(|error| {
            tracing::error!(provider = name, error = format!("{error:#}"), "no access to Google Cloud");
            (StatusCode::BAD_GATEWAY, format!("{} did not accept its service account", provider.title))
        });
    }
    let own = accounts::is_own(provider);
    if !own && (provider.auth != Auth::SignIn || provider.sign_in_url.is_none()) {
        return Ok(None);
    }
    match current(app, provider, user, name).await {
        Ok(Some(token)) => Ok(Some(token)),
        Ok(None) if own => {
            Err((StatusCode::UNAUTHORIZED, format!("Sign in to {} first, at {}/tools", provider.title, app.config().public_url)))
        }
        Ok(None) => {
            let message = format!(
                "Sign in to {} in your coding agent and point it at /{name}/v1, or sign in with: meterhouse login {name}",
                provider.title
            );
            Err((StatusCode::UNAUTHORIZED, message))
        }
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "cannot read a sign-in");
            Err((StatusCode::SERVICE_UNAVAILABLE, "Meterhouse cannot read your sign-in".into()))
        }
    }
}

async fn current(app: &App, provider: &Provider, user: i64, name: &str) -> Result<Option<String>> {
    let store = &app.store;
    let client = |saved: &Saved| -> Result<Option<Client>> {
        let Some(client) = &saved.client else { return Ok(None) };
        Ok(Some(serde_json::from_str(&store.seal.open(client)?)?))
    };
    let find = |sql| sqlx::query_as::<_, Saved>(sql).bind(user).bind(name);
    match find(FIND).fetch_optional(&store.pool).await? {
        None => return Ok(None),
        // The sign-in was for another server that had this name or address.
        Some(saved) if client(&saved)?.map(|c| c.server) != accounts::is_own(provider).then(|| provider.base_url.clone()) => return Ok(None),
        Some(saved) if saved.renew_at > Utc::now() => return store.seal.open(&saved.access_token).map(Some),
        Some(_) => {}
    }
    // A refresh token works once, and using it twice ends the sign-in. So one request renews while the rest wait.
    let mut tx = store.pool.begin().await?;
    let locked = format!("{FIND} FOR UPDATE");
    let saved = match find(&locked).fetch_optional(&mut *tx).await? {
        None => return Ok(None),
        Some(saved) if saved.renew_at > Utc::now() => return store.seal.open(&saved.access_token).map(Some),
        Some(saved) => saved,
    };
    let refresh_token = store.seal.open(&saved.refresh_token)?;
    let client = client(&saved)?;
    let renewed = match &client {
        _ if refresh_token.is_empty() => Ok(Err("invalid_grant".into())),
        Some(client) => accounts::tokens(app, client, &[("grant_type", "refresh_token"), ("refresh_token", &refresh_token)]).await,
        None => {
            let grant = json!({"grant_type": "refresh_token", "refresh_token": refresh_token});
            tokens(&app.http, provider.sign_in_url.as_deref().unwrap_or_default(), grant).await
        }
    };
    match renewed {
        Ok(Ok(mut new)) => {
            // Some services let the same one be used again.
            if new.refresh_token.is_empty() {
                new.refresh_token = refresh_token;
            }
            save(&mut *tx, store, user, name, &new, client.as_ref()).await?;
            tx.commit().await?;
            Ok(Some(new.access_token))
        }
        Ok(Err(reason)) if reason == "invalid_grant" => {
            let delete = "DELETE FROM sign_ins WHERE user_id = $1 AND provider = $2";
            sqlx::query(delete).bind(user).bind(name).execute(&mut *tx).await?;
            tx.commit().await?;
            Ok(None)
        }
        // The old token usually has a few minutes left, so the next request can try again.
        failed => {
            let reason = failed.map_or_else(|e| format!("{e:#}"), |r| r.err().unwrap_or_default());
            tracing::warn!(provider = name, reason, "cannot renew a sign-in");
            store.seal.open(&saved.access_token).map(Some)
        }
    }
}
