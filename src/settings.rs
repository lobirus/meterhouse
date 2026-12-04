//! Providers, routes and rules changed in the console or on the command line.

use std::path::Path;

use anyhow::{Context, Result, bail};
use sqlx::types::Json;

use crate::{
    config::{Config, Files, Price, Saved, SavedProvider},
    options::SAVED,
    routing::Route,
    rules::Rule,
    server::App,
    store::Store,
};

pub async fn load(store: &Store) -> Result<Saved> {
    let rows: Vec<(String, Json<toml::Table>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT name, settings, key FROM saved_providers").fetch_all(&store.pool).await?;
    let open = |name: &str, key: Vec<u8>| match store.seal.open(&key) {
        Ok(key) => Some(key),
        Err(error) => {
            tracing::error!(provider = name, %error, "cannot use a saved key");
            None
        }
    };
    let providers = rows.into_iter().map(|(name, settings, key)| {
        let key = key.and_then(|k| open(&name, k));
        (name, SavedProvider { settings: settings.0, key })
    });
    let routes: Vec<(String, Json<Route>)> =
        sqlx::query_as("SELECT name, value FROM saved_routes").fetch_all(&store.pool).await?;
    let routes = routes.into_iter().map(|(name, route)| (name, route.0));
    let rules: Vec<(i64, Json<Rule>)> = sqlx::query_as("SELECT id, value FROM rules ORDER BY id").fetch_all(&store.pool).await?;
    let rules = rules.into_iter().map(|(id, rule)| Rule { id: Some(id), ..rule.0 });
    let sections: Vec<(String, Vec<u8>)> = sqlx::query_as("SELECT name, value FROM saved_settings").fetch_all(&store.pool).await?;
    let mut options = toml::Table::new();
    for (name, value) in sections {
        match store.seal.open(&value).and_then(|text| Ok(toml::from_str::<toml::Table>(&text)?)) {
            Ok(section) => _ = options.insert(name, section.into()),
            Err(error) => tracing::error!(section = name, %error, "cannot use saved settings"),
        }
    }
    Ok(Saved { providers: providers.collect(), routes: routes.collect(), rules: rules.collect(), options })
}

/// Changes some settings of a section. An empty text goes back to the default.
pub async fn set_options(store: &Store, path: &Path, name: &str, mut changes: toml::Table) -> Result<()> {
    let files = Files::read(path).await?;
    let mut saved = load(store).await?;
    // What cannot be shown comes back as it was.
    changes.retain(|_, value| value.as_str() != Some(SAVED));
    if let Some(fixed) = files.config(&saved)?.file_options.get(name).and_then(|s| s.as_table()?.keys().find(|k| changes.contains_key(*k)).cloned()) {
        bail!("{fixed} is set in {}. Change it there", path.display());
    }
    let section = saved.options.entry(name).or_insert_with(|| toml::Table::new().into()).as_table_mut().context("not a section")?;
    section.extend(changes);
    section.retain(|_, value| value.as_str() != Some(""));
    let text = toml::to_string(section)?;
    files.config(&saved)?;
    let sql = "INSERT INTO saved_settings (name, value) VALUES ($1, $2) ON CONFLICT (name) DO UPDATE SET value = excluded.value";
    sqlx::query(sql).bind(name).bind(store.seal.close(&text)).execute(&store.pool).await?;
    Ok(())
}

pub async fn config(store: &Store, path: &Path) -> Result<Config> {
    Files::read(path).await?.config(&load(store).await?)
}

/// Changes some settings of a provider, or adds one. An empty key removes the saved key.
pub async fn change_provider(
    store: &Store,
    path: &Path,
    name: &str,
    settings: toml::Table,
    key: Option<&str>,
) -> Result<()> {
    let valid = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if name.is_empty() || !name.chars().all(valid) {
        bail!("use only a-z, 0-9 and - in the name, such as gpu-1");
    }
    let files = Files::read(path).await?;
    let mut saved = load(store).await?;
    if let Some(now) = files.config(&saved)?.providers.get(name) {
        if now.in_file && !settings.is_empty() {
            bail!("{name} is set in {}. Change it there", path.display());
        }
        if now.key_in_file && key.is_some() {
            bail!("the key of {name} is set in secrets.env. Change it there");
        }
    }
    let provider = saved.providers.entry(name.into()).or_default();
    provider.settings.extend(settings);
    if let Some(key) = key.map(str::trim) {
        provider.key = Some(key.to_string()).filter(|k| !k.is_empty());
    }
    save_provider(store, &files, &saved, name).await
}

/// Sets what a model costs, or goes back to the price that is known.
pub async fn set_price(store: &Store, path: &Path, name: &str, model: &str, price: Option<Price>) -> Result<()> {
    let files = Files::read(path).await?;
    let mut saved = load(store).await?;
    if files.config(&saved)?.providers.get(name).with_context(|| format!("there is no provider named {name:?}"))?.in_file {
        bail!("{name} is set in {}. Change it there", path.display());
    }
    let provider = saved.providers.entry(name.into()).or_default();
    let models = provider.settings.entry("models").or_insert_with(|| toml::Table::new().into());
    let models = models.as_table_mut().context("models must be a table")?;
    match price {
        Some(price) => {
            let mut price = toml::Table::try_from(price)?;
            // The higher prices for long prompts belonged to the price that was known.
            price.insert("tiers".into(), toml::Value::Array(vec![]));
            models.insert(model.into(), price.into())
        }
        None => models.remove(model),
    };
    save_provider(store, &files, &saved, name).await
}

async fn save_provider(store: &Store, files: &Files, saved: &Saved, name: &str) -> Result<()> {
    // A mistake is reported now, before it can reach the running gateway.
    files.config(saved)?;
    let provider = saved.providers[name].clone();
    sqlx::query(
        "INSERT INTO saved_providers (name, settings, key) VALUES ($1, $2, $3)
         ON CONFLICT (name) DO UPDATE SET settings = excluded.settings, key = excluded.key",
    )
    .bind(name)
    .bind(Json(provider.settings))
    .bind(provider.key.map(|k| store.seal.close(&k)))
    .execute(&store.pool)
    .await?;
    Ok(())
}

/// Forgets what was saved. A built-in provider goes back to how it came.
pub async fn remove_provider(store: &Store, name: &str) -> Result<()> {
    let done = sqlx::query("DELETE FROM saved_providers WHERE name = $1").bind(name).execute(&store.pool).await?;
    if done.rows_affected() == 0 {
        bail!("nothing is saved for {name}");
    }
    Ok(())
}

/// Sets a model name people can ask for. Without targets, it is removed.
pub async fn set_route(store: &Store, path: &Path, name: &str, route: &Route) -> Result<()> {
    let name = name.trim();
    let config = config(store, path).await?;
    if config.file_routes.contains(name) {
        bail!("{name} is set in {}. Change it there", path.display());
    }
    if route.targets.is_empty() {
        sqlx::query("DELETE FROM saved_routes WHERE name = $1").bind(name).execute(&store.pool).await?;
        return Ok(());
    }
    if name.is_empty() {
        bail!("the name is missing");
    }
    for target in &route.targets {
        if !target.split_once('/').is_some_and(|(p, m)| config.providers.contains_key(p) && !m.is_empty()) {
            bail!("{target:?} must be provider/model, with a provider that exists");
        }
    }
    let sql = "INSERT INTO saved_routes (name, value) VALUES ($1, $2)
               ON CONFLICT (name) DO UPDATE SET value = excluded.value";
    sqlx::query(sql).bind(name).bind(Json(route)).execute(&store.pool).await?;
    Ok(())
}

/// Adds a rule, or changes the one with this number.
pub async fn set_rule(store: &Store, id: Option<i64>, rule: &Rule) -> Result<()> {
    rule.check()?;
    let sql = match id {
        None => "INSERT INTO rules (value) VALUES ($1)",
        Some(_) => "UPDATE rules SET value = $1 WHERE id = $2",
    };
    let done = sqlx::query(sql).bind(Json(rule)).bind(id).execute(&store.pool).await?;
    match done.rows_affected() {
        0 => bail!("that rule was removed"),
        _ => Ok(()),
    }
}

/// Rules name people and teams, so they follow when a name changes.
pub async fn rename_in_rules(app: &App, old: &str, new: &str) -> Result<()> {
    for rule in app.config().rules.iter().filter(|r| r.who.iter().any(|w| w.eq_ignore_ascii_case(old))) {
        let mut rule = rule.clone();
        rule.who.iter_mut().filter(|w| w.eq_ignore_ascii_case(old)).for_each(|w| *w = new.into());
        if let Some(id) = rule.id {
            set_rule(&app.store, Some(id), &rule).await?;
        }
    }
    app.reload().await
}

pub async fn remove_rule(store: &Store, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM rules WHERE id = $1").bind(id).execute(&store.pool).await?;
    Ok(())
}
