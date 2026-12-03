//! Browser sign-in, so people can use their own subscription without an API key.
//!
//! This is OAuth device sign-in (RFC 8628) as OpenCode Console runs it.

use std::{io::IsTerminal, process::Stdio, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use axum::http::StatusCode;
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::{config::Auth, server::App};

/// The name people see when they approve the sign-in.
const CLIENT: &str = "meterhouse";
const FIND: &str = "SELECT access_token, refresh_token, renew_at FROM sign_ins WHERE user_id = $1 AND provider = $2";

#[derive(sqlx::FromRow)]
struct Saved {
    access_token: String,
    refresh_token: String,
    renew_at: DateTime<Utc>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_in: i64,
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
    if let Some(reason) = body["error"].as_str() {
        return Ok(Err(reason.into()));
    }
    // The parser's own message could quote a token.
    let tokens = serde_json::from_value(body).map_err(|_| anyhow!("the sign-in page answered {status}"))?;
    Ok(Ok(tokens))
}

async fn save(db: impl sqlx::PgExecutor<'_>, user: i64, provider: &str, t: &Tokens) -> sqlx::Result<()> {
    // Renewed a little early, so a token never runs out on its way to the provider.
    let renew_at = Utc::now() + TimeDelta::seconds(t.expires_in - (t.expires_in / 2).min(300));
    sqlx::query(
        "INSERT INTO sign_ins (user_id, provider, access_token, refresh_token, renew_at) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id, provider) DO UPDATE SET access_token = excluded.access_token,
            refresh_token = excluded.refresh_token, renew_at = excluded.renew_at",
    )
    .bind(user)
    .bind(provider)
    .bind(&t.access_token)
    .bind(&t.refresh_token)
    .bind(renew_at)
    .execute(db)
    .await?;
    Ok(())
}

/// Asks the person to approve in their browser and waits for it.
pub async fn login(http: &reqwest::Client, db: &PgPool, base: &str, user: i64, provider: &str) -> Result<()> {
    #[derive(Deserialize)]
    struct Code {
        device_code: String,
        user_code: String,
        verification_uri_complete: String,
        expires_in: u64,
        interval: u64,
    }
    let (status, body) = post(http, &format!("{base}/device/code"), json!({"supports_org_scope": true})).await?;
    let code: Code = serde_json::from_value(body).map_err(|_| anyhow!("the sign-in page answered {status}"))?;
    let site = reqwest::Url::parse(base)?;
    let link = site.join(&code.verification_uri_complete)?;
    if link.origin() != site.origin() {
        bail!("the sign-in link leads to another site: {link}");
    }
    println!("Approve the sign-in in your browser. The code is {}\n{link}", code.user_code);
    if std::io::stdout().is_terminal() {
        let open = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let _ = std::process::Command::new(open).arg(link.as_str()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }

    let grant = json!({"grant_type": "urn:ietf:params:oauth:grant-type:device_code", "device_code": code.device_code});
    let mut wait = Duration::from_secs(code.interval);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(code.expires_in);
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(wait).await;
        match tokens(http, base, grant.clone()).await? {
            Ok(tokens) => return Ok(save(db, user, provider, &tokens).await?),
            Err(reason) => match reason.as_str() {
                "authorization_pending" => {}
                "slow_down" => wait += Duration::from_secs(5),
                "access_denied" => bail!("the sign-in was denied"),
                "expired_token" => break,
                _ => bail!("the sign-in failed: {reason}"),
            },
        }
    }
    bail!("the code ran out before it was approved. Run the command again")
}

/// Forgets the sign-in here and ends it at the provider. False if there was none.
pub async fn logout(http: &reqwest::Client, db: &PgPool, base: &str, user: i64, provider: &str) -> Result<bool> {
    let delete = "DELETE FROM sign_ins WHERE user_id = $1 AND provider = $2 RETURNING refresh_token";
    let token: Option<String> = sqlx::query_scalar(delete).bind(user).bind(provider).fetch_optional(db).await?;
    let Some(token) = token else { return Ok(false) };
    let body = json!({"token": token, "token_type_hint": "refresh_token", "client_id": CLIENT});
    let reply = http.post(format!("{base}/oauth/revoke")).timeout(Duration::from_secs(15)).json(&body).send().await;
    reply.and_then(|r| r.error_for_status()).context("signed out here, but the provider could not be told")?;
    Ok(true)
}

/// The caller's own token, for providers that people sign in to.
pub async fn token(app: &App, user: i64, name: &str) -> Result<Option<String>, (StatusCode, String)> {
    let provider = &app.config.providers[name];
    let (Auth::SignIn, Some(base)) = (provider.auth, &provider.sign_in_url) else { return Ok(None) };
    match current(app, base, user, name).await {
        Ok(Some(token)) => Ok(Some(token)),
        Ok(None) => {
            let message = format!("Sign in to {} first: meterhouse login {name}", provider.title);
            Err((StatusCode::UNAUTHORIZED, message))
        }
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "cannot read a sign-in");
            Err((StatusCode::SERVICE_UNAVAILABLE, "Meterhouse cannot reach its database".into()))
        }
    }
}

async fn current(app: &App, base: &str, user: i64, name: &str) -> Result<Option<String>> {
    let find = |sql| sqlx::query_as::<_, Saved>(sql).bind(user).bind(name);
    match find(FIND).fetch_optional(&app.store.pool).await? {
        None => return Ok(None),
        Some(saved) if saved.renew_at > Utc::now() => return Ok(Some(saved.access_token)),
        Some(_) => {}
    }
    // A refresh token works once, and using it twice ends the sign-in. So one request renews while the rest wait.
    let mut tx = app.store.pool.begin().await?;
    let locked = format!("{FIND} FOR UPDATE");
    let saved = match find(&locked).fetch_optional(&mut *tx).await? {
        None => return Ok(None),
        Some(saved) if saved.renew_at > Utc::now() => return Ok(Some(saved.access_token)),
        Some(saved) => saved,
    };
    let grant = json!({"grant_type": "refresh_token", "refresh_token": saved.refresh_token});
    match tokens(&app.http, base, grant).await {
        Ok(Ok(new)) => {
            save(&mut *tx, user, name, &new).await?;
            tx.commit().await?;
            Ok(Some(new.access_token))
        }
        Ok(Err(reason)) if reason == "invalid_grant" => {
            sqlx::query("DELETE FROM sign_ins WHERE user_id = $1 AND provider = $2")
                .bind(user)
                .bind(name)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            Ok(None)
        }
        // The old token usually has a few minutes left, so the next request can try again.
        failed => {
            let reason = failed.map_or_else(|e| format!("{e:#}"), |r| r.err().unwrap_or_default());
            tracing::warn!(provider = name, reason, "cannot renew a sign-in");
            Ok(Some(saved.access_token))
        }
    }
}
