//! Which models each provider offers and what they cost, refreshed in the background.

use std::{
    collections::{BTreeMap, HashMap},
    sync::RwLock,
    time::Duration,
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use futures_util::future::join_all;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::{
    config::{Auth, Catalog, Config, ModelPrice, Price, Provider, Tier},
    server::App,
};

type Models = BTreeMap<String, Option<ModelPrice>>;

/// What models.dev says about one provider.
#[derive(Deserialize)]
struct Market {
    models: HashMap<String, MarketModel>,
}

#[derive(Deserialize)]
struct MarketModel {
    cost: Option<MarketCost>,
    #[serde(flatten)]
    facts: Facts,
}

/// What a model can do.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Facts {
    description: Option<String>,
    release_date: Option<String>,
    /// Such as `deprecated`.
    status: Option<String>,
    reasoning: bool,
    tool_call: bool,
    open_weights: bool,
    limit: Size,
    modalities: Kinds,
}

/// The most tokens it takes.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Size {
    context: i64,
    output: i64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Kinds {
    input: Vec<String>,
    output: Vec<String>,
}

/// Dollars per million tokens. Some models have no price per token.
#[derive(Deserialize)]
struct MarketCost {
    input: Option<f64>,
    output: Option<f64>,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
    #[serde(default)]
    tiers: Vec<MarketCost>,
    tier: Option<MarketTier>,
}

#[derive(Deserialize)]
struct MarketTier {
    size: i64,
}

impl MarketCost {
    fn price(&self) -> Option<Price> {
        Some(Price { input: self.input?, output: self.output?, cache_read: self.cache_read, cache_write: self.cache_write, cache_write_1h: None })
    }

    fn all(&self) -> Option<ModelPrice> {
        let tiers = self.tiers.iter().filter_map(|t| Some(Tier { min_prompt_tokens: t.tier.as_ref()?.size + 1, price: t.price()? }));
        Some(ModelPrice { price: self.price()?, tiers: tiers.collect() })
    }
}

#[derive(Default)]
pub struct ModelList {
    fetched: RwLock<HashMap<String, Models>>,
    market: RwLock<HashMap<String, Models>>,
    facts: RwLock<AllFacts>,
}

impl ModelList {
    /// Fetches every list at once, then again each hour. Lists that fail are retried each minute.
    /// `ready` is told when the first round is over.
    pub async fn refresh_forever(app: &App, ready: oneshot::Sender<()>) {
        let mut ready = Some(ready);
        let mut wait: HashMap<String, u32> = HashMap::new();
        loop {
            let config = app.config();
            wait.values_mut().for_each(|minutes| *minutes = minutes.saturating_sub(1));
            let wants_prices = config.providers.values().any(|p| p.models_dev.is_some() && p.problem().is_none())
                && wait.get(MARKET).is_none_or(|m| *m == 0);
            let due = config.providers.iter().filter_map(|(name, provider)| {
                let idle = provider.problem().is_some() || wait.get(name).is_some_and(|m| *m > 0);
                let catalog = provider.catalog.as_ref().filter(|_| !idle)?;
                Some(async move {
                    match fetch(provider, catalog, &app.http).await {
                        Ok(models) => {
                            tracing::info!(provider = name, models = models.len(), "model list updated");
                            app.models.fetched.write().unwrap().insert(name.clone(), models);
                            Some((name.clone(), 60))
                        }
                        Err(error) => {
                            tracing::warn!(provider = name, error = format!("{error:#}"), "no model list");
                            None
                        }
                    }
                })
            });
            let prices = async {
                match market(&app.http).await {
                    Ok((prices, facts)) => {
                        *app.models.market.write().unwrap() = prices;
                        *app.models.facts.write().unwrap() = facts;
                        Some((MARKET.into(), 360))
                    }
                    Err(error) => {
                        tracing::warn!(error = format!("{error:#}"), "no prices from models.dev");
                        None
                    }
                }
            };
            // Each list is used as soon as it is there, so a slow one does not hold up the others.
            let (lists, prices) = tokio::join!(join_all(due.collect::<Vec<_>>()), async { if wants_prices { prices.await } else { None } });
            wait.extend(lists.into_iter().flatten().chain(prices));
            if let Some(ready) = ready.take() {
                let _ = ready.send(());
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                _ = app.config_changed.notified() => wait.clear(),
            }
        }
    }

    pub fn has(&self, name: &str, provider: &Provider, model: &str) -> bool {
        provider.models.contains_key(model)
            || self.fetched.read().unwrap().get(name).is_some_and(|m| m.contains_key(model))
    }

    pub fn names(&self, name: &str, provider: &Provider) -> Vec<String> {
        let fetched = self.fetched.read().unwrap();
        let mut names: Vec<String> = provider.models.keys().cloned().collect();
        names.extend(fetched.get(name).into_iter().flat_map(|m| m.keys().cloned()));
        names.sort();
        names.dedup();
        names
    }

    pub fn facts(&self, provider: &Provider, model: &str) -> Option<Facts> {
        let facts = self.facts.read().unwrap();
        let list = facts.get(provider.models_dev.as_ref()?)?;
        list.get(model).or_else(|| list.get(model.split_once('/')?.1)).cloned()
    }

    pub fn price(&self, config: &Config, name: &str, model: &str) -> Option<ModelPrice> {
        let provider = config.providers.get(name)?;
        if let Some(own) = provider.models.get(model) {
            return Some(own.clone());
        }
        if let Some(other) = provider.prices_from.as_deref().filter(|o| *o != name) {
            return self.price(config, other, model);
        }
        // Providers answer to dated names such as claude-haiku-4-5-20251001.
        let undated = model
            .rsplit_once('-')
            .filter(|(_, date)| date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
            .map(|(base, _)| base);
        let (fetched, market) = (self.fetched.read().unwrap(), self.market.read().unwrap());
        let lists = [fetched.get(name), provider.models_dev.as_ref().and_then(|name| market.get(name))];
        [Some(model), undated]
            .into_iter()
            .flatten()
            .find_map(|m| {
                provider.models.get(m).cloned().or_else(|| lists.iter().flatten().find_map(|list| list.get(m)?.clone()))
                    // Some want google/gemini-3.8-flash where models.dev only says gemini-3.8-flash.
                    .or_else(|| lists[1]?.get(m.split_once('/')?.1)?.clone())
            })
            .or_else(|| provider.default_price.map(|price| ModelPrice { price, tiers: vec![] }))
    }
}

/// Cannot be the name of a provider.
const MARKET: &str = "/models.dev";

type AllFacts = HashMap<String, HashMap<String, Facts>>;

async fn market(http: &reqwest::Client) -> Result<(HashMap<String, Models>, AllFacts)> {
    let all: HashMap<String, Market> = http.get("https://models.dev/api.json").timeout(Duration::from_secs(60)).send().await?.error_for_status()?.json().await?;
    let (mut prices, mut facts) = (HashMap::new(), HashMap::new());
    for (name, market) in all {
        let known = market.models.iter().map(|(id, model)| (id.clone(), model.facts.clone()));
        facts.insert(name.clone(), known.collect());
        prices.insert(name, market.models.into_iter().map(|(id, model)| (id, model.cost.and_then(|c| c.all()))).collect());
    }
    Ok((prices, facts))
}

/// Several keys have spaces or lines between them.
fn first(keys: &str) -> &str {
    keys.split_whitespace().next().unwrap_or_default()
}

async fn fetch(provider: &Provider, catalog: &Catalog, http: &reqwest::Client) -> Result<Models> {
    let mut request = http.get(provider.url(&catalog.url)).timeout(Duration::from_secs(30));
    // The key goes to the provider's own address only, never to someone else's price list.
    if let (Some(key), false) = (&provider.key, catalog.url.starts_with("http")) {
        request = match provider.auth {
            Auth::XApiKey => request.header("x-api-key", first(key)),
            Auth::ApiKey => request.header("api-key", first(key)),
            _ => request.bearer_auth(first(key)),
        };
    }
    let body: Value = request.send().await?.error_for_status()?.json().await?;
    parse(&body, catalog)
}

fn parse(body: &Value, catalog: &Catalog) -> Result<Models> {
    let list = body.get("data").unwrap_or(body).as_array().context("not a list of models")?;
    let per_million = 1_000_000.0 / f64::from(catalog.per_tokens);
    let number = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|n| *n >= 0.0);
    let at = |entry: &Value, pointer: &Option<String>| {
        number(entry.pointer(pointer.as_deref()?)?).map(|n| n * per_million)
    };
    let price = |entry: &Value| {
        Some(Price {
            input: at(entry, &catalog.input)?,
            output: at(entry, &catalog.output)?,
            cache_read: at(entry, &catalog.cache_read),
            cache_write: at(entry, &catalog.cache_write),
            cache_write_1h: None,
        })
    };
    let models = list.iter().filter_map(|entry| {
        let id = entry.get("id")?.as_str()?;
        let id = match &catalog.strip_prefix {
            Some(prefix) => id.strip_prefix(prefix.as_str())?,
            None => id,
        };
        let base = price(entry);
        let tiers = catalog.tiers.as_deref().and_then(|t| entry.pointer(t)?.as_array());
        // Tier entries hold the same fields as the base price, without the parent object.
        let tiers = tiers.into_iter().flatten().filter_map(|t| {
            let wrapped = serde_json::json!({ "pricing": t });
            Some(Tier { min_prompt_tokens: t.get("min_prompt_tokens")?.as_i64()?, price: price(&wrapped)? })
        });
        let full = base.map(|price| ModelPrice { price, tiers: tiers.collect() });
        Some((id.to_string(), full))
    });
    Ok(models.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_models_dev() {
        let cost = r#"{"input": 2, "output": 10, "tiers": [{"input": 4, "output": 15, "tier": {"type": "context", "size": 272000}}]}"#;
        let price = serde_json::from_str::<MarketCost>(cost).unwrap().all().unwrap();
        assert_eq!((price.price.output, price.tiers[0].min_prompt_tokens, price.tiers[0].price.input), (10.0, 272_001, 4.0));
        assert!(serde_json::from_str::<MarketCost>(r#"{"output_audio": 1}"#).unwrap().all().is_none());
    }

    #[test]
    fn reads_prices_tiers_and_unpriced_models() {
        let catalog: Catalog = toml::from_str(
            r#"
            url = "/models"
            strip_prefix = "openai/"
            input = "/pricing/prompt"
            output = "/pricing/completion"
            tiers = "/pricing/overrides"
            "#,
        )
        .unwrap();
        let body = json!({"data": [
            {"id": "openai/a", "pricing": {"prompt": "0.000002", "completion": "0.00001",
             "overrides": [{"min_prompt_tokens": 272000, "prompt": "0.000004", "completion": "0.00002"}]}},
            {"id": "openai/b"},
            {"id": "other/c"}
        ]});
        let models = parse(&body, &catalog).unwrap();
        assert_eq!(models.len(), 2);
        let a = models["a"].as_ref().unwrap();
        assert!((a.price.input - 2.0).abs() < 1e-9 && (a.tiers[0].price.output - 20.0).abs() < 1e-9);
        assert!(models["b"].is_none(), "no price must not become a price of zero");
        assert_eq!(parse(&json!([{"id": "openai/x"}]), &catalog).unwrap().len(), 1, "bare arrays work too");
    }
}
