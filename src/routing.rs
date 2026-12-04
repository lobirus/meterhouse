//! Which provider and model answer a request, and in which order they are tried.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::{
    config::{Auth, Config, Provider},
    server::App,
    shape::{Shape, When},
};

/// A provider and its model.
pub type Target = (String, String);

/// A model name people can ask for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Written")]
pub struct Route {
    /// `provider/model`
    pub targets: Vec<String>,
    pub pick: Pick,
    /// How much of the traffic each target gets with `balance`. Missing ones count as 1.
    pub weights: Vec<u32>,
    /// The requests each target goes first for. Missing ones are for any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<When>,
    /// Try the next target when there is no answer after this many seconds.
    pub timeout: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Pick {
    /// The first one that works.
    #[default]
    Order,
    Balance,
    Fastest,
    Cheapest,
}

/// Just the targets is enough.
#[derive(Deserialize)]
#[serde(untagged)]
enum Written {
    List(Vec<String>),
    Full {
        targets: Vec<String>,
        #[serde(default)]
        pick: Pick,
        #[serde(default)]
        weights: Vec<u32>,
        #[serde(default)]
        when: Vec<When>,
        timeout: Option<u64>,
    },
}

impl From<Written> for Route {
    fn from(written: Written) -> Self {
        match written {
            Written::List(targets) => Self { targets, ..Self::default() },
            Written::Full { targets, pick, weights, when, timeout } => Self { targets, pick, weights, when, timeout },
        }
    }
}

/// How targets did lately.
#[derive(Default)]
pub struct Health(Mutex<HashMap<Target, State>>);

#[derive(Default)]
struct State {
    failures: u32,
    rest_until: Option<Instant>,
    /// A moving average.
    first_byte_ms: Option<f64>,
}

/// After this many failures in a row, a target rests while others can answer.
const FAILURES: u32 = 3;
const REST: Duration = Duration::from_secs(30);

impl Health {
    pub fn report(&self, target: &Target, first_byte_ms: Option<f64>) {
        let mut states = self.0.lock().unwrap();
        let state = states.entry(target.clone()).or_default();
        match first_byte_ms {
            Some(ms) => {
                state.failures = 0;
                state.rest_until = None;
                state.first_byte_ms = Some(state.first_byte_ms.map_or(ms, |old| old * 0.8 + ms * 0.2));
            }
            None => {
                state.failures += 1;
                if state.failures >= FAILURES {
                    state.rest_until = Some(Instant::now() + REST);
                }
            }
        }
    }

    fn resting(&self, target: &Target) -> bool {
        let states = self.0.lock().unwrap();
        states.get(target).and_then(|s| s.rest_until).is_some_and(|until| until > Instant::now())
    }

    fn first_byte_ms(&self, target: &Target) -> f64 {
        // One that was never tried goes first, or nobody would ever find out.
        self.0.lock().unwrap().get(target).and_then(|s| s.first_byte_ms).unwrap_or(0.0)
    }

    /// Targets that kept failing in the last minutes.
    pub fn failing(&self) -> Vec<Target> {
        let states = self.0.lock().unwrap();
        let lately = |s: &State| s.rest_until.is_some_and(|until| until.elapsed() < Duration::from_secs(300));
        states.iter().filter(|(_, s)| lately(s)).map(|(t, _)| t.clone()).collect()
    }
}

/// The targets in the order to try them. `session` keeps a conversation on one target, where its prompt cache is.
fn order(app: &App, config: &Config, route: &Route, mut targets: Vec<Target>, session: Option<u64>, shape: &Shape) -> Vec<Target> {
    let place = |t: &Target| route.targets.iter().position(|r| r.split_once('/') == Some((&t.0, &t.1)));
    match route.pick {
        Pick::Order => {}
        Pick::Balance => {
            let weight = |t: &Target| place(t).and_then(|i| route.weights.get(i)).copied().unwrap_or(1) as u64;
            let total: u64 = targets.iter().map(weight).sum();
            if total > 0 {
                let mut at = session.unwrap_or_else(|| rand::rng().random()) % total;
                let chosen = targets.iter().position(|t| {
                    let w = weight(t);
                    let here = at < w;
                    at = at.saturating_sub(w);
                    here
                });
                let chosen = targets.remove(chosen.unwrap_or(0));
                targets.insert(0, chosen);
            }
        }
        Pick::Fastest => targets.sort_by(|a, b| app.health.first_byte_ms(a).total_cmp(&app.health.first_byte_ms(b))),
        Pick::Cheapest => {
            let price = |t: &Target| {
                app.models.price(config, &t.0, &t.1).map_or(f64::MAX, |p| p.price.input * 3.0 + p.price.output)
            };
            targets.sort_by(|a, b| price(a).total_cmp(&price(b)));
        }
    }
    // The order stays the same otherwise.
    targets.sort_by_key(|t| {
        let fits = match place(t).and_then(|i| route.when.get(i)).copied().unwrap_or_default() {
            When::Any => 1,
            when if shape.is(when) => 0,
            _ => 2,
        };
        (app.health.resting(t), fits)
    });
    targets
}

pub fn provider<'a>(config: &'a Config, name: &str) -> Result<&'a Provider, String> {
    let provider = config.providers.get(name).ok_or_else(|| format!("there is no provider named {name:?}"))?;
    match provider.problem() {
        None => Ok(provider),
        Some(problem) => Err(format!("provider {name} is not available: {problem}")),
    }
}

/// The targets to try, in order. `only` is the provider whose own address the request came to.
pub fn resolve(
    app: &App,
    config: &Config,
    only: Option<&str>,
    model: &str,
    has_claude_login: bool,
    session: Option<u64>,
    shape: &Shape,
) -> Result<Vec<Target>, String> {
    let providers = &config.providers;
    let usable = |name: &str| provider(config, name).map(|_| ());
    if let Some(name) = only {
        usable(name)?;
        let model = model.strip_prefix(name).and_then(|m| m.strip_prefix('/')).unwrap_or(model);
        return Ok(vec![(name.into(), model.into())]);
    }
    if let Some(route) = config.routes.get(model) {
        let all: Vec<Target> =
            route.targets.iter().filter_map(|t| t.split_once('/')).map(|(p, m)| (p.into(), m.into())).collect();
        let ready: Vec<_> = all.iter().filter(|(p, _)| usable(p).is_ok()).cloned().collect();
        return match ready.is_empty() {
            true => Err(usable(&all[0].0).unwrap_err()),
            false => Ok(order(app, config, route, ready, session, shape)),
        };
    }
    if let Some((name, rest)) = model.split_once('/').filter(|(p, _)| providers.contains_key(*p)) {
        usable(name)?;
        return Ok(vec![(name.into(), rest.into())]);
    }

    // A bare model name: whoever lists it, or else whoever its prefix belongs to.
    let ready: HashMap<&String, _> = providers
        .iter()
        .filter(|(_, p)| p.problem().is_none() && (p.auth == Auth::ClaudeLogin) <= has_claude_login)
        .collect();
    let by_prefix = |p: &Provider| p.model_prefixes.iter().any(|x| model.starts_with(x.as_str()));
    if let Some((name, _)) = ready.iter().find(|(_, p)| p.auth == Auth::ClaudeLogin && by_prefix(p)) {
        return Ok(vec![(name.to_string(), model.into())]);
    }
    let mut found: Vec<&String> =
        ready.iter().filter(|(name, p)| app.models.has(name, p, model)).map(|(name, _)| *name).collect();
    if found.is_empty() {
        found = ready.iter().filter(|(_, p)| by_prefix(p)).map(|(name, _)| *name).collect();
    }
    found.sort();
    match found.as_slice() {
        [] => Err(format!("no available provider has a model named {model:?}")),
        [name] => Ok(vec![(name.to_string(), model.into())]),
        // Picking one silently could cost more than the caller expects.
        many => {
            let options: Vec<String> = many.iter().map(|name| format!("{name}/{model}")).collect();
            Err(format!("several providers have {model:?}. Use one of: {}", options.join(", ")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_route_can_be_just_its_targets() {
        let routes: HashMap<String, Route> =
            toml::from_str("a = [\"x/y\"]\nb = { targets = [\"x/y\", \"x/z\"], pick = \"balance\", weights = [3] }").unwrap();
        assert_eq!((routes["a"].targets.len(), routes["a"].pick), (1, Pick::Order));
        assert_eq!((routes["b"].targets.len(), routes["b"].pick), (2, Pick::Balance));
    }

    #[test]
    fn a_failing_target_rests() {
        let (health, target) = (Health::default(), ("a".to_string(), "b".to_string()));
        (0..FAILURES).for_each(|_| health.report(&target, None));
        assert!(health.resting(&target));
        health.report(&target, Some(5.0));
        assert!(!health.resting(&target) && health.failing().is_empty());
    }
}
