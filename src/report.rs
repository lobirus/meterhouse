//! What the request record says: totals, trends and single requests.

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, QueryBuilder};

use crate::people::Scope;

/// Which requests to look at. A list matches any of its values, and an empty one matches everything.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    user: Vec<String>,
    team: Vec<String>,
    project: Vec<String>,
    provider: Vec<String>,
    model: Vec<String>,
    target: Vec<String>,
    /// The model name that was asked for.
    asked: Vec<String>,
    /// The program that asked.
    app: Vec<String>,
    /// The conversation.
    session: Vec<String>,
    key: Vec<String>,
    tag: Vec<String>,
    /// Calls to tools only count when they are asked for.
    api: Vec<String>,
    billing: Vec<String>,
    outcome: Vec<String>,
    error: Vec<String>,
    /// Text anywhere in the names, tags or error of a request.
    search: Option<String>,
    /// Billionths of a dollar.
    min_cost: Option<i64>,
    min_tokens: Option<i64>,
    /// Milliseconds.
    min_duration: Option<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Page {
    /// A column of `RequestRow`, with a minus in front for the largest first.
    sort: String,
    limit: i64,
    offset: i64,
}

impl Default for Page {
    fn default() -> Self {
        Self { sort: "-started_at".into(), limit: 100, offset: 0 }
    }
}

#[derive(sqlx::FromRow, Serialize)]
pub struct Metrics {
    pub requests: i64,
    pub errors: i64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    /// See `RequestRow`.
    pub parts: Vec<i64>,
    /// Money owed to providers, in billionths of a dollar.
    pub cost_nanousd: i64,
    /// What seat usage would have cost at API prices.
    pub seat_value_nanousd: i64,
    /// Requests that worked but whose cost is unknown.
    pub unpriced: i64,
    /// Half of the requests finished within `p50_ms`, and 95% within `p95_ms`.
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub first_byte_ms: Option<f64>,
    pub last_used_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow, Serialize)]
pub struct UsageRow {
    pub name: String,
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub metrics: Metrics,
}

#[derive(sqlx::FromRow, Serialize)]
pub struct TrendRow {
    /// When the hour, day, week or month starts, in the time zone asked for.
    pub at: String,
    pub name: String,
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub metrics: Metrics,
}

#[derive(sqlx::FromRow, Serialize)]
pub struct RequestRow {
    pub id: i64,
    pub started_at: DateTime<Utc>,
    pub email: String,
    pub team: Option<String>,
    pub project: Option<String>,
    pub key: String,
    pub tags: Vec<String>,
    pub api: String,
    pub requested_model: String,
    pub provider: String,
    pub model: String,
    pub billing: String,
    pub streamed: bool,
    pub status: i16,
    pub outcome: String,
    pub error: Option<String>,
    pub attempts: i16,
    pub app: Option<String>,
    pub session: Option<String>,
    /// About how many input tokens were instructions, definitions of tools, their results, and messages.
    pub parts: Option<Vec<i64>>,
    /// The answer came from memory.
    pub cached: bool,
    /// Its text can be read.
    pub kept: bool,
    pub input_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cost_nanousd: Option<i64>,
    pub first_byte_ms: Option<i32>,
    pub duration_ms: i32,
}

/// What a `RequestRow` needs from `TABLES`.
pub const ROW: &str = "r.id, r.started_at, u.email, t.name AS team, p.name AS project, k.prefix AS key, r.tags, r.api, r.requested_model,
    r.provider, r.model, r.billing, r.streamed, r.status, r.outcome, r.error, r.attempts, r.app, r.session, r.parts, r.cached,
    EXISTS (SELECT FROM texts x WHERE x.request_id = r.id) AS kept, r.input_tokens,
    r.cache_read_tokens, r.cache_write_tokens, r.output_tokens, r.cost_nanousd, r.first_byte_ms, r.duration_ms";

const METRICS: &str = "count(*) AS requests,
    count(*) FILTER (WHERE r.outcome = 'error') AS errors,
    coalesce(sum(r.input_tokens), 0)::bigint AS input_tokens,
    coalesce(sum(r.cache_read_tokens), 0)::bigint AS cache_read_tokens,
    coalesce(sum(r.cache_write_tokens), 0)::bigint AS cache_write_tokens,
    coalesce(sum(r.output_tokens), 0)::bigint AS output_tokens,
    ARRAY[coalesce(sum(r.parts[1]), 0), coalesce(sum(r.parts[2]), 0), coalesce(sum(r.parts[3]), 0), coalesce(sum(r.parts[4]), 0)]::bigint[] AS parts,
    coalesce(sum(r.cost_nanousd) FILTER (WHERE r.billing = 'metered'), 0)::bigint AS cost_nanousd,
    coalesce(sum(r.cost_nanousd) FILTER (WHERE r.billing = 'seat'), 0)::bigint AS seat_value_nanousd,
    count(*) FILTER (WHERE r.cost_nanousd IS NULL AND r.outcome <> 'error') AS unpriced,
    percentile_cont(0.5) WITHIN GROUP (ORDER BY r.duration_ms) AS p50_ms,
    percentile_cont(0.95) WITHIN GROUP (ORDER BY r.duration_ms) AS p95_ms,
    percentile_cont(0.5) WITHIN GROUP (ORDER BY r.first_byte_ms) AS first_byte_ms,
    max(r.started_at) AS last_used_at";

pub const TABLES: &str = "FROM requests r JOIN users u ON u.id = r.user_id JOIN api_keys k ON k.id = r.key_id
    LEFT JOIN projects p ON p.id = r.project_id LEFT JOIN teams t ON t.id = r.team_id";

const TEAM: &str = "coalesce(t.name, '(none)')";
const PROJECT: &str = "coalesce(p.name, '(none)')";
const APP: &str = "coalesce(r.app, '(none)')";
const SESSION: &str = "coalesce(r.session, '(none)')";
const ERROR: &str = "coalesce(r.error, '(none)')";
const TARGET: &str = "r.provider || '/' || r.model";
const TAGS: &str = "CASE WHEN r.tags = '{}' THEN ARRAY['(none)'] ELSE r.tags END";

/// The column to group by, and the join it needs.
fn grouping(by: &str) -> Result<(&'static str, String)> {
    let column = match by {
        "" => "''",
        "user" => "u.email",
        "team" => TEAM,
        "project" => PROJECT,
        "model" => "r.model",
        "provider" => "r.provider",
        "target" => TARGET,
        "asked" => "r.requested_model",
        "app" => APP,
        "session" => SESSION,
        "key" => "k.prefix",
        "billing" => "r.billing",
        "api" => "r.api",
        "outcome" => "r.outcome",
        "error" => ERROR,
        // A request with several tags counts under each of them.
        "tag" => return Ok(("g.tag", format!("CROSS JOIN LATERAL unnest({TAGS}) AS g(tag)"))),
        _ => bail!("cannot group by {by:?}"),
    };
    Ok((column, String::new()))
}

impl Filter {
    pub fn since(from: DateTime<Utc>) -> Self {
        Self { from: Some(from), ..Self::default() }
    }

    pub fn between(from: DateTime<Utc>, to: DateTime<Utc>) -> Self {
        Self { to: Some(to), ..Self::since(from) }
    }

    fn apply<'a>(&'a self, q: &mut QueryBuilder<'a, Postgres>, scope: Scope, by: &str) {
        q.push(" WHERE true");
        if self.api.is_empty() && by != "api" {
            q.push(" AND r.api <> 'tools'");
        }
        if let Some(user) = scope.user {
            q.push(" AND r.user_id = ").push_bind(user);
        }
        if let Some(team) = scope.team {
            q.push(" AND r.team_id = ").push_bind(team);
        }
        if let Some(from) = self.from {
            q.push(" AND r.started_at >= ").push_bind(from);
        }
        if let Some(to) = self.to {
            q.push(" AND r.started_at < ").push_bind(to);
        }
        let lists = [
            ("u.email", &self.user),
            (TEAM, &self.team),
            (PROJECT, &self.project),
            ("r.provider", &self.provider),
            ("r.model", &self.model),
            (TARGET, &self.target),
            ("r.requested_model", &self.asked),
            (APP, &self.app),
            (SESSION, &self.session),
            ("k.prefix", &self.key),
            ("r.api", &self.api),
            ("r.billing", &self.billing),
            ("r.outcome", &self.outcome),
            (ERROR, &self.error),
        ];
        for (column, values) in lists.into_iter().filter(|(_, values)| !values.is_empty()) {
            q.push(format!(" AND {column} = ANY(")).push_bind(values).push(")");
        }
        if !self.tag.is_empty() {
            q.push(format!(" AND {TAGS} && ")).push_bind(&self.tag);
        }
        if let Some(text) = self.search.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            q.push(
                " AND strpos(lower(concat_ws(' ', u.email, t.name, p.name, k.prefix, r.requested_model, r.provider, r.model,
                    r.app, r.session, r.error, array_to_string(r.tags, ' '))), lower(",
            );
            q.push_bind(text).push(")) > 0");
        }
        if let Some(cost) = self.min_cost {
            q.push(" AND r.cost_nanousd >= ").push_bind(cost);
        }
        if let Some(tokens) = self.min_tokens {
            q.push(" AND r.input_tokens + r.cache_read_tokens + r.cache_write_tokens + r.output_tokens >= ");
            q.push_bind(tokens);
        }
        if let Some(duration) = self.min_duration {
            q.push(" AND r.duration_ms >= ").push_bind(duration);
        }
    }
}

/// Totals for each person, model and so on. With an empty `by`, one row with everything, or none.
pub async fn usage(db: &PgPool, by: &str, filter: &Filter, scope: Scope) -> Result<Vec<UsageRow>> {
    let (column, join) = grouping(by)?;
    let mut q = QueryBuilder::new(format!("SELECT {column} AS name, {METRICS} {TABLES} {join}"));
    filter.apply(&mut q, scope, by);
    q.push(" GROUP BY 1 ORDER BY cost_nanousd DESC, requests DESC");
    Ok(q.build_query_as().fetch_all(db).await?)
}

/// The same totals for every hour, day, week or month that had requests.
pub async fn trend(
    db: &PgPool,
    by: &str,
    step: &str,
    zone: &str,
    filter: &Filter,
    scope: Scope,
) -> Result<Vec<TrendRow>> {
    let (column, join) = grouping(by)?;
    if !["hour", "day", "week", "month"].contains(&step) {
        bail!("cannot show a trend by {step:?}");
    }
    let mut q = QueryBuilder::new(format!("SELECT to_char(date_trunc('{step}', r.started_at AT TIME ZONE "));
    // Browsers know some time zones under names that PostgreSQL does not.
    q.push("(SELECT coalesce((SELECT name FROM pg_timezone_names WHERE name = ").push_bind(zone).push("), 'UTC'))");
    q.push(format!("), 'YYYY-MM-DD\"T\"HH24:MI') AS at, {column} AS name, {METRICS} {TABLES} {join}"));
    filter.apply(&mut q, scope, by);
    q.push(" GROUP BY 1, 2 ORDER BY 1, 2");
    Ok(q.build_query_as().fetch_all(db).await?)
}

pub async fn requests(db: &PgPool, filter: &Filter, page: &Page, scope: Scope) -> Result<Vec<RequestRow>> {
    let (column, order) = match page.sort.strip_prefix('-') {
        Some(column) => (column, "DESC"),
        None => (page.sort.as_str(), "ASC"),
    };
    let column = match column {
        "email" => "u.email",
        "team" => "t.name",
        "project" => "p.name",
        "key" => "k.prefix",
        "started_at" | "tags" | "api" | "requested_model" | "provider" | "model" | "billing" | "streamed" | "status" | "outcome"
        | "error" | "attempts" | "app" | "session" | "input_tokens" | "cache_read_tokens" | "cache_write_tokens" | "output_tokens"
        | "cost_nanousd" | "first_byte_ms" | "duration_ms" => &format!("r.{column}"),
        _ => bail!("cannot sort by {column:?}"),
    };
    let mut q = QueryBuilder::new(format!("SELECT {ROW} {TABLES}"));
    filter.apply(&mut q, scope, "");
    q.push(format!(" ORDER BY {column} {order} NULLS LAST, r.id {order} LIMIT "));
    q.push_bind(page.limit.clamp(1, 10_000)).push(" OFFSET ").push_bind(page.offset.max(0));
    Ok(q.build_query_as().fetch_all(db).await?)
}
