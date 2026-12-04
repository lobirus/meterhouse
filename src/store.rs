//! PostgreSQL: people, keys and the request record.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use axum::body::Bytes;
use chrono::{DateTime, Utc};
use rand::Rng;
use sha2::{Digest, Sha256};
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, PgPool, postgres::PgPoolOptions};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::{
    config::Billing,
    people::{self, Scope},
    seal::Seal,
    usage::Usage,
};

pub const KEY_PREFIX: &str = "mh-";

#[derive(Clone)]
pub struct Store {
    pub pool: PgPool,
    pub seal: Arc<Seal>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Caller {
    pub key_id: i64,
    pub user_id: i64,
    pub team_id: Option<i64>,
    pub project_id: Option<i64>,
    /// The first characters of the key.
    pub key: String,
    pub email: String,
    pub team: Option<String>,
    pub project: Option<String>,
}

const CALLER: &str = "SELECT k.id AS key_id, k.user_id, u.team_id, k.project_id, k.prefix AS key, u.email, t.name AS team, p.name AS project
    FROM api_keys k JOIN users u ON u.id = k.user_id LEFT JOIN teams t ON t.id = u.team_id LEFT JOIN projects p ON p.id = k.project_id
    WHERE k.revoked_at IS NULL AND (k.expires_at IS NULL OR k.expires_at > now()) AND u.disabled_at IS NULL";

#[derive(sqlx::FromRow, serde::Serialize)]
pub struct KeyRow {
    pub prefix: String,
    pub email: String,
    pub title: Option<String>,
    pub project: Option<String>,
    pub manages: bool,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Default, Serialize, Deserialize, sqlx::FromRow)]
#[serde(default)]
pub struct KeySettings {
    pub title: Option<String>,
    pub project: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    /// Also works for the console's API, as the person it belongs to.
    pub manages: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Error,
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct Record {
    pub started_at: DateTime<Utc>,
    pub caller: Caller,
    pub tags: Vec<String>,
    pub api: &'static str,
    pub requested_model: String,
    pub provider: String,
    pub model: String,
    pub billing: Billing,
    pub streamed: bool,
    pub status: u16,
    pub outcome: Outcome,
    pub error: Option<String>,
    pub attempts: i16,
    pub usage: Usage,
    pub cost_nanousd: Option<i64>,
    /// The answer was given before and came from memory.
    pub cached: bool,
    /// For rules that keep the text.
    pub kept: Option<Kept>,
    /// The program that asked, and its conversation.
    pub app: Option<String>,
    pub session: Option<String>,
    /// Input tokens by what they were for. See src/shape.rs.
    pub parts: Option<Vec<i64>>,
    /// The `traceparent` the client sent.
    pub trace: Option<String>,
    pub first_byte_ms: Option<i32>,
    pub duration_ms: i32,
}

/// What went to the provider and what came back.
#[derive(Debug, Clone)]
pub struct Kept {
    pub request: Bytes,
    pub answer: Bytes,
    pub days: i32,
}

pub fn hash(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

pub fn random_text() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut rng = rand::rng();
    (0..40).map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char).collect()
}

/// Finds or creates a project.
async fn project(db: impl PgExecutor<'_>, name: Option<&str>) -> sqlx::Result<Option<i64>> {
    let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else { return Ok(None) };
    let sql = "INSERT INTO projects (name) VALUES ($1) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id";
    sqlx::query_scalar(sql).bind(name).fetch_one(db).await.map(Some)
}

impl Store {
    pub async fn connect(url: &str, secret: Option<&str>) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(20)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await
            .context("cannot connect to PostgreSQL")?;
        sqlx::migrate!().run(&pool).await.context("cannot update the database")?;
        Ok(Self { pool, seal: Arc::new(Seal::new(secret)) })
    }

    pub async fn ping(&self) -> bool {
        sqlx::query("SELECT 1").execute(&self.pool).await.is_ok()
    }

    pub async fn caller(&self, key: &str) -> sqlx::Result<Option<Caller>> {
        sqlx::query_as(&format!("{CALLER} AND k.hash = $1")).bind(hash(key)).fetch_optional(&self.pool).await
    }

    /// Someone who tries a model in the console. That counts under a key of its own, which nobody knows.
    pub async fn in_console(&self, user: i64, email: &str) -> Result<Caller> {
        const TITLE: &str = "Console";
        let sql = format!("{CALLER} AND k.user_id = $1 AND k.title = $2 LIMIT 1");
        let find = || sqlx::query_as(&sql).bind(user).bind(TITLE).fetch_optional(&self.pool);
        if let Some(caller) = find().await? {
            return Ok(caller);
        }
        self.create_key(email, &KeySettings { title: Some(TITLE.into()), ..KeySettings::default() }).await?;
        find().await?.context("the key was revoked")
    }

    /// The person with this email address, or the only person there is.
    pub async fn person(&self, email: Option<&str>) -> Result<(i64, String)> {
        let found: Vec<(i64, String)> =
            sqlx::query_as("SELECT id, email FROM users WHERE $1 IS NULL OR email = lower($1) LIMIT 2")
                .bind(email)
                .fetch_all(&self.pool)
                .await?;
        match (<[_; 1]>::try_from(found), email) {
            (Ok([person]), _) => Ok(person),
            (Err(_), Some(email)) => bail!("{email} has no key yet. Create one with: meterhouse key create {email}"),
            (Err(none), None) if none.is_empty() => bail!("create a key first: meterhouse key create you@example.com"),
            (Err(_), None) => bail!("say whose account it is with --email"),
        }
    }

    /// Returns the full key. It cannot be shown again.
    pub async fn create_key(&self, email: &str, settings: &KeySettings) -> Result<String> {
        let key = format!("{KEY_PREFIX}{}", random_text());
        let mut tx = self.pool.begin().await?;
        let user = people::add(&mut *tx, email).await?;
        let project = project(&mut *tx, settings.project.as_deref()).await?;
        let sql = "INSERT INTO api_keys (prefix, hash, user_id, project_id, title, expires_at, manages)
                   VALUES ($1, $2, $3, $4, NULLIF(trim($5), ''), $6, $7)";
        sqlx::query(sql)
            .bind(&key[..11])
            .bind(hash(&key))
            .bind(user)
            .bind(project)
            .bind(&settings.title)
            .bind(settings.expires_at)
            .bind(settings.manages)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(key)
    }

    pub async fn key_settings(&self, prefix: &str) -> Result<KeySettings> {
        let sql = "SELECT k.title, p.name AS project, k.expires_at, k.manages FROM api_keys k LEFT JOIN projects p ON p.id = k.project_id
                   WHERE k.prefix = $1 AND k.revoked_at IS NULL";
        let found = sqlx::query_as(sql).bind(prefix).fetch_optional(&self.pool).await?;
        found.with_context(|| format!("no active key starts with {prefix:?}"))
    }

    pub async fn change_key(&self, prefix: &str, settings: &KeySettings) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let project = project(&mut *tx, settings.project.as_deref()).await?;
        let sql = "UPDATE api_keys SET title = NULLIF(trim($2), ''), project_id = $3, expires_at = $4, manages = $5
                   WHERE prefix = $1 AND revoked_at IS NULL";
        sqlx::query(sql)
            .bind(prefix)
            .bind(&settings.title)
            .bind(project)
            .bind(settings.expires_at)
            .bind(settings.manages)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The keys someone may see.
    pub async fn keys(&self, scope: Scope) -> sqlx::Result<Vec<KeyRow>> {
        sqlx::query_as(
            "SELECT k.prefix, u.email, k.title, p.name AS project, k.manages, k.created_at, k.expires_at, k.revoked_at,
                (SELECT max(r.started_at) FROM requests r WHERE r.user_id = k.user_id AND r.key_id = k.id) AS last_used_at
             FROM api_keys k JOIN users u ON u.id = k.user_id LEFT JOIN projects p ON p.id = k.project_id
             WHERE ($1 IS NULL OR k.user_id = $1) AND ($2 IS NULL OR u.team_id = $2) ORDER BY k.id",
        )
        .bind(scope.user)
        .bind(scope.team)
        .fetch_all(&self.pool)
        .await
    }

    pub async fn revoke_key(&self, prefix: &str) -> Result<()> {
        let sql = "UPDATE api_keys SET revoked_at = now() WHERE prefix = $1 AND revoked_at IS NULL";
        if sqlx::query(sql).bind(prefix).execute(&self.pool).await?.rows_affected() == 0 {
            bail!("no active key starts with {prefix:?}");
        }
        Ok(())
    }

    async fn insert(&self, r: &Record) -> sqlx::Result<()> {
        let known = r.usage.input.is_some();
        let mut tx = self.pool.begin().await?;
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO requests (started_at, key_id, user_id, project_id, tags, api, requested_model, provider,
                model, billing, streamed, status, outcome, error, attempts, input_tokens, cache_read_tokens,
                cache_write_tokens, output_tokens, cost_nanousd, first_byte_ms, duration_ms, team_id, cached, app, session, parts)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27) RETURNING id",
        )
        .bind(r.started_at)
        .bind(r.caller.key_id)
        .bind(r.caller.user_id)
        .bind(r.caller.project_id)
        .bind(&r.tags)
        .bind(r.api)
        .bind(&r.requested_model)
        .bind(&r.provider)
        .bind(&r.model)
        .bind(match r.billing {
            Billing::Metered => "metered",
            Billing::Seat => "seat",
        })
        .bind(r.streamed)
        .bind(r.status as i16)
        .bind(match r.outcome {
            Outcome::Ok => "ok",
            Outcome::Error => "error",
            Outcome::Cancelled => "cancelled",
        })
        .bind(&r.error)
        .bind(r.attempts)
        .bind(r.usage.input)
        .bind(known.then_some(r.usage.cache_read))
        .bind(known.then_some(r.usage.cache_write + r.usage.cache_write_1h))
        .bind(r.usage.output)
        .bind(r.cost_nanousd)
        .bind(r.first_byte_ms)
        .bind(r.duration_ms)
        .bind(r.caller.team_id)
        .bind(r.cached)
        .bind(&r.app)
        .bind(&r.session)
        .bind(&r.parts)
        .fetch_one(&mut *tx)
        .await?;
        if let Some(kept) = &r.kept {
            let close = |text: &Bytes| self.seal.close(&String::from_utf8_lossy(text));
            let sql = "INSERT INTO texts (request_id, request, answer, delete_at) VALUES ($1, $2, $3, now() + make_interval(days => $4))";
            sqlx::query(sql).bind(id).bind(close(&kept.request)).bind(close(&kept.answer)).bind(kept.days).execute(&mut *tx).await?;
        }
        tx.commit().await
    }

    /// Writes records in the background so requests never wait for them. A database outage
    /// delays records instead of losing them, up to the size of the queue. The task ends
    /// once every sender is gone and the queue is empty.
    pub fn writer(&self) -> (mpsc::Sender<Record>, JoinHandle<()>) {
        let (tx, mut rx) = mpsc::channel::<Record>(100_000);
        let store = self.clone();
        let task = tokio::spawn(async move {
            while let Some(record) = rx.recv().await {
                while let Err(error) = store.insert(&record).await {
                    // Bad data, broken references and SQL mistakes fail every time. The rest is worth a retry.
                    let code = error.as_database_error().and_then(|e| e.code()).unwrap_or_default();
                    if ["22", "23", "42"].iter().any(|class| code.starts_with(class)) {
                        tracing::error!(%error, ?record, "usage record rejected by the database");
                        break;
                    }
                    tracing::warn!(%error, waiting = rx.len(), "cannot save usage, retrying");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        });
        (tx, task)
    }
}
