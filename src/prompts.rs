//! Instructions that apps use by name, so they can change without a new version of the app.
//!
//! A request asks for one the way OpenAI's Responses API does it:
//! `"prompt": {"id": "support", "version": "3", "variables": {"customer": "Ana"}}`

use std::sync::LazyLock;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::to_raw_value};
use sqlx::PgPool;

use crate::{proxy::Fields, server::Api};

#[derive(Serialize, sqlx::FromRow)]
pub struct Prompt {
    pub name: String,
    pub version: i32,
    pub text: String,
    pub who: String,
    pub at: DateTime<Utc>,
}

/// Every version, the newest first.
pub async fn list(db: &PgPool) -> sqlx::Result<Vec<Prompt>> {
    sqlx::query_as("SELECT * FROM prompts ORDER BY name, version DESC").fetch_all(db).await
}

pub async fn save(db: &PgPool, name: &str, text: &str, who: &str) -> Result<i32> {
    let valid = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    if name.is_empty() || !name.chars().all(valid) || name.starts_with(THEIRS) {
        bail!("use only letters, digits, -, _ and . in the name, such as support-reply");
    }
    if text.trim().is_empty() {
        bail!("the prompt is empty");
    }
    let sql = "INSERT INTO prompts (name, version, text, who) SELECT $1, coalesce(max(version), 0) + 1, $2, $3 FROM prompts WHERE name = $1 RETURNING version";
    Ok(sqlx::query_scalar(sql).bind(name).bind(text).bind(who).fetch_one(db).await?)
}

pub async fn remove(db: &PgPool, name: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM prompts WHERE name = $1").bind(name).execute(db).await.map(|_| ())
}

/// Prompts saved at OpenAI start like this, and OpenAI finds them itself.
const THEIRS: &str = "pmpt_";

#[derive(Deserialize)]
struct Wanted {
    id: String,
    version: Option<Value>,
    #[serde(default)]
    variables: serde_json::Map<String, Value>,
}

static VARIABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*([A-Za-z0-9_.-]+)\s*\}\}").expect("it is valid"));

fn fill(text: &str, variables: &serde_json::Map<String, Value>) -> Result<String> {
    if let Some(missing) = VARIABLE.captures_iter(text).find(|c| !variables.contains_key(&c[1])) {
        bail!("the variable {} is missing", &missing[1]);
    }
    let value = |c: &regex::Captures| match &variables[&c[1]] {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    Ok(VARIABLE.replace_all(text, value).into_owned())
}

/// Puts the prompt a request asks for in front of its own instructions. Returns its name and version.
pub async fn apply(db: &PgPool, api: Api, fields: &mut Fields) -> Result<Option<String>> {
    let Some(Ok(wanted)) = fields.get("prompt").map(|p| serde_json::from_str::<Wanted>(p.get())) else { return Ok(None) };
    if wanted.id.starts_with(THEIRS) {
        return Ok(None);
    }
    let version = match &wanted.version {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.parse::<i32>()?),
        Some(number) => Some(number.as_i64().unwrap_or(0) as i32),
    };
    let sql = "SELECT * FROM prompts WHERE name = $1 AND ($2 IS NULL OR version = $2) ORDER BY version DESC LIMIT 1";
    let found: Option<Prompt> = sqlx::query_as(sql).bind(&wanted.id).bind(version).fetch_optional(db).await?;
    let Some(prompt) = found else { bail!("there is no prompt named {:?} with that version", wanted.id) };
    let text = fill(&prompt.text, &wanted.variables)?;

    fields.shift_remove("prompt");
    let take = |name: &str| fields.get(name).and_then(|v| serde_json::from_str::<Value>(v.get()).ok()).unwrap_or_default();
    let (name, value) = match api {
        Api::Chat => {
            let mut messages = take("messages").as_array().cloned().unwrap_or_default();
            messages.insert(0, json!({"role": "system", "content": text}));
            ("messages", messages.into())
        }
        Api::Responses => ("instructions", join(text, take("instructions"))),
        Api::Messages | Api::CountTokens => ("system", join(text, take("system"))),
        _ => bail!("prompts are for conversations"),
    };
    fields.insert(name.into(), to_raw_value(&value)?);
    Ok(Some(format!("{}@{}", prompt.name, prompt.version)))
}

fn join(text: String, own: Value) -> Value {
    match own {
        Value::String(own) if !own.is_empty() => format!("{text}\n\n{own}").into(),
        Value::Array(mut parts) => {
            parts.insert(0, json!({"type": "text", "text": text}));
            parts.into()
        }
        _ => text.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables() {
        let variables = json!({"name": "Ana {{x}}", "n": 3}).as_object().unwrap().clone();
        assert_eq!(fill("Hi {{name}}, {{ n }} new. {code}", &variables).unwrap(), "Hi Ana {{x}}, 3 new. {code}");
        assert!(fill("{{other}}", &variables).unwrap_err().to_string().contains("other"));
    }
}
