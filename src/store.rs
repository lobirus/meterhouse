//! PostgreSQL: people, keys and the request record.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use rand::Rng;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::{config::Billing, people, seal::Seal, usage::Usage};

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
    pub project_id: Option<i64>,
}

#[derive(sqlx::FromRow, serde::Serialize)]
pub struct KeyRow {
    pub prefix: String,
    pub email: String,
    pub project: Option<String>,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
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
    pub first_byte_ms: Option<i32>,
    pub duration_ms: i32,
}

/// One day's usage, in the person's own time zone.
#[derive(sqlx::FromRow, serde::Serialize)]
pub struct DayRow {
    pub day: String,
    pub requests: i64,
    pub errors: i64,
    pub input_tokens: i64,
    pub cached_tokens: i64,
    pub output_tokens: i64,
    pub cost_nanousd: i64,
    pub seat_value_nanousd: i64,
    pub unpriced: i64,
}

#[derive(serde::Deserialize)]
pub struct RequestFilter {
    /// Only requests older than this one.
    before: Option<i64>,
    email: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    outcome: Option<String>,
}

#[derive(sqlx::FromRow, serde::Serialize)]
pub struct RequestRow {
    pub id: i64,
    pub started_at: DateTime<Utc>,
    pub email: String,
    pub project: Option<String>,
    pub key: String,
    pub tags: Vec<String>,
    pub requested_model: String,
    pub provider: String,
    pub model: String,
    pub billing: String,
    pub status: i16,
    pub outcome: String,
    pub error: Option<String>,
    pub attempts: i16,
    pub input_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cost_nanousd: Option<i64>,
    pub first_byte_ms: Option<i32>,
    pub duration_ms: i32,
}

#[derive(sqlx::FromRow, serde::Serialize)]
pub struct UsageRow {
    pub name: String,
    pub requests: i64,
    pub input_tokens: i64,
    pub cached_tokens: i64,
    pub output_tokens: i64,
    /// Money owed to providers, in billionths of a dollar.
    pub cost_nanousd: i64,
    /// What seat usage would have cost at API prices.
    pub seat_value_nanousd: i64,
    /// Requests that worked but whose cost is unknown.
    pub unpriced: i64,
}

pub fn hash(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

pub fn random_text() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut rng = rand::rng();
    (0..40).map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char).collect()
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
        sqlx::query_as(
            "SELECT k.id AS key_id, k.user_id, k.project_id FROM api_keys k JOIN users u ON u.id = k.user_id
             WHERE k.hash = $1 AND k.revoked_at IS NULL AND u.disabled_at IS NULL",
        )
        .bind(hash(key))
        .fetch_optional(&self.pool)
        .await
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
    pub async fn create_key(&self, email: &str, project: Option<&str>) -> Result<String> {
        let key = format!("{KEY_PREFIX}{}", random_text());
        let mut tx = self.pool.begin().await?;
        let user = people::add(&mut *tx, email).await?;
        let project: Option<i64> = match project.map(str::trim).filter(|p| !p.is_empty()) {
            Some(name) => Some(
                sqlx::query_scalar(
                    "INSERT INTO projects (name) VALUES ($1) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id",
                )
                .bind(name)
                .fetch_one(&mut *tx)
                .await?,
            ),
            None => None,
        };
        sqlx::query("INSERT INTO api_keys (prefix, hash, user_id, project_id) VALUES ($1, $2, $3, $4)")
            .bind(&key[..11])
            .bind(hash(&key))
            .bind(user)
            .bind(project)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(key)
    }

    /// Everyone's keys, or one person's.
    pub async fn keys(&self, user: Option<i64>) -> sqlx::Result<Vec<KeyRow>> {
        sqlx::query_as(
            "SELECT k.prefix, u.email, p.name AS project, k.created_at, k.revoked_at,
                (SELECT max(r.started_at) FROM requests r WHERE r.user_id = k.user_id AND r.key_id = k.id) AS last_used_at
             FROM api_keys k JOIN users u ON u.id = k.user_id LEFT JOIN projects p ON p.id = k.project_id
             WHERE $1 IS NULL OR k.user_id = $1 ORDER BY k.id",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await
    }

    /// With a user, only that person's key can be revoked.
    pub async fn revoke_key(&self, prefix: &str, user: Option<i64>) -> Result<()> {
        let sql = "UPDATE api_keys SET revoked_at = now()
                   WHERE prefix = $1 AND revoked_at IS NULL AND ($2 IS NULL OR user_id = $2)";
        let done = sqlx::query(sql)
            .bind(prefix)
            .bind(user)
            .execute(&self.pool)
            .await?;
        if done.rows_affected() == 0 {
            bail!("no active key starts with {prefix:?}");
        }
        Ok(())
    }

    /// Everyone's usage, or one person's.
    pub async fn usage(&self, by: &str, from: DateTime<Utc>, user: Option<i64>) -> Result<Vec<UsageRow>> {
        let (column, join) = match by {
            "user" => ("u.email", ""),
            "project" => ("coalesce(p.name, '(none)')", ""),
            "model" => ("r.model", ""),
            "provider" => ("r.provider", ""),
            "key" => ("k.prefix", ""),
            // A request with several tags counts under each of them.
            "tag" => (
                "coalesce(t.tag, '(none)')",
                "LEFT JOIN LATERAL unnest(r.tags) AS t(tag) ON true",
            ),
            _ => bail!("cannot group by {by:?}"),
        };
        let sql = format!(
            "SELECT {column} AS name, count(*) AS requests,
                coalesce(sum(r.input_tokens), 0)::bigint AS input_tokens,
                coalesce(sum(r.cache_read_tokens + r.cache_write_tokens), 0)::bigint AS cached_tokens,
                coalesce(sum(r.output_tokens), 0)::bigint AS output_tokens,
                coalesce(sum(r.cost_nanousd) FILTER (WHERE r.billing = 'metered'), 0)::bigint AS cost_nanousd,
                coalesce(sum(r.cost_nanousd) FILTER (WHERE r.billing = 'seat'), 0)::bigint AS seat_value_nanousd,
                count(*) FILTER (WHERE r.cost_nanousd IS NULL AND r.outcome <> 'error') AS unpriced
             FROM requests r JOIN users u ON u.id = r.user_id JOIN api_keys k ON k.id = r.key_id
                LEFT JOIN projects p ON p.id = r.project_id {join}
             WHERE r.started_at >= $1 AND ($2 IS NULL OR r.user_id = $2)
             GROUP BY 1 ORDER BY cost_nanousd DESC, requests DESC"
        );
        Ok(sqlx::query_as(&sql).bind(from).bind(user).fetch_all(&self.pool).await?)
    }

    /// Every day since `from`, including the quiet ones.
    pub async fn days(&self, from: DateTime<Utc>, zone: &str, user: Option<i64>) -> sqlx::Result<Vec<DayRow>> {
        sqlx::query_as(
            "WITH zone AS (
                SELECT coalesce((SELECT name FROM pg_timezone_names WHERE name = $2), 'UTC') AS name
             ), used AS (
                SELECT (started_at AT TIME ZONE zone.name)::date AS day, count(*) AS requests,
                    count(*) FILTER (WHERE outcome = 'error') AS errors,
                    sum(input_tokens) AS input, sum(cache_read_tokens + cache_write_tokens) AS cached,
                    sum(output_tokens) AS output,
                    sum(cost_nanousd) FILTER (WHERE billing = 'metered') AS cost,
                    sum(cost_nanousd) FILTER (WHERE billing = 'seat') AS seat,
                    count(*) FILTER (WHERE cost_nanousd IS NULL AND outcome <> 'error') AS unpriced
                FROM requests, zone WHERE started_at >= $1 AND ($3 IS NULL OR user_id = $3) GROUP BY 1
             )
             SELECT d::date::text AS day, coalesce(requests, 0) AS requests, coalesce(errors, 0) AS errors,
                coalesce(input, 0)::bigint AS input_tokens, coalesce(cached, 0)::bigint AS cached_tokens,
                coalesce(output, 0)::bigint AS output_tokens, coalesce(cost, 0)::bigint AS cost_nanousd,
                coalesce(seat, 0)::bigint AS seat_value_nanousd, coalesce(unpriced, 0) AS unpriced
             FROM zone, generate_series(($1 AT TIME ZONE zone.name)::date, (now() AT TIME ZONE zone.name)::date, '1 day') d
             LEFT JOIN used ON used.day = d::date ORDER BY d",
        )
        .bind(from)
        .bind(zone)
        .bind(user)
        .fetch_all(&self.pool)
        .await
    }

    /// The latest requests first, 50 at a time.
    pub async fn requests(&self, f: &RequestFilter, user: Option<i64>) -> sqlx::Result<Vec<RequestRow>> {
        sqlx::query_as(
            "SELECT r.id, r.started_at, u.email, p.name AS project, k.prefix AS key, r.tags, r.requested_model,
                r.provider, r.model, r.billing, r.status, r.outcome, r.error, r.attempts, r.input_tokens,
                r.cache_read_tokens, r.cache_write_tokens, r.output_tokens, r.cost_nanousd, r.first_byte_ms, r.duration_ms
             FROM requests r JOIN users u ON u.id = r.user_id JOIN api_keys k ON k.id = r.key_id
                LEFT JOIN projects p ON p.id = r.project_id
             WHERE ($1 IS NULL OR r.user_id = $1) AND ($2 IS NULL OR r.id < $2) AND ($3 IS NULL OR u.email = $3)
                AND ($4 IS NULL OR r.provider = $4) AND ($5 IS NULL OR r.model = $5) AND ($6 IS NULL OR r.outcome = $6)
             ORDER BY r.id DESC LIMIT 50",
        )
        .bind(user)
        .bind(f.before)
        .bind(&f.email)
        .bind(&f.provider)
        .bind(&f.model)
        .bind(&f.outcome)
        .fetch_all(&self.pool)
        .await
    }

    async fn insert(&self, r: &Record) -> sqlx::Result<()> {
        let known = r.usage.input.is_some();
        sqlx::query(
            "INSERT INTO requests (started_at, key_id, user_id, project_id, tags, api, requested_model, provider,
                model, billing, streamed, status, outcome, error, attempts, input_tokens, cache_read_tokens,
                cache_write_tokens, output_tokens, cost_nanousd, first_byte_ms, duration_ms)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22)",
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
        .execute(&self.pool)
        .await?;
        Ok(())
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
