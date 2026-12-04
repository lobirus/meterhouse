//! Settings and provider definitions.
//!
//! Every provider is a TOML table. The ones in `providers/` are built into the program;
//! `meterhouse.toml` can change them or add new ones.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize};

use crate::{
    https::Https,
    mcp,
    options::{self, Options},
    routing::Route,
    rules::Rule,
    server::Api,
    shared,
};

static BUILT_IN: Dir = include_dir!("$CARGO_MANIFEST_DIR/providers");

/// Definitions that only make sense once a `base_url` is given.
const TEMPLATES: [&str; 6] = ["vllm", "sglang", "generic", "azure", "vertex", "mcp"];

pub struct Config {
    pub listen: String,
    pub https: Https,
    /// The address people use, when it differs from `listen`.
    pub public_url: String,
    pub providers: BTreeMap<String, Provider>,
    pub routes: BTreeMap<String, Route>,
    /// Routes set in meterhouse.toml, so the console cannot change them.
    pub file_routes: BTreeSet<String>,
    /// Models whose price was set in the console.
    pub own_prices: BTreeSet<(String, String)>,
    pub rules: Vec<Rule>,
    /// Where days, weeks and months start.
    pub time_zone: String,
    pub options: Options,
    /// The same as it was written, with nothing filled in.
    pub written: toml::Table,
    /// The part of it that is in meterhouse.toml or the environment.
    pub file_options: toml::Table,
}

/// Settings made in the console or on the command line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Saved {
    pub providers: BTreeMap<String, SavedProvider>,
    pub routes: BTreeMap<String, Route>,
    pub rules: Vec<Rule>,
    /// Sections of `Options`.
    pub options: toml::Table,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SavedProvider {
    pub settings: toml::Table,
    pub key: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default = "default_listen")]
    listen: String,
    #[serde(default)]
    https: Https,
    public_url: Option<String>,
    #[serde(default)]
    providers: BTreeMap<String, toml::Table>,
    #[serde(default)]
    routes: BTreeMap<String, Route>,
    #[serde(default)]
    rules: Vec<Rule>,
    time_zone: Option<String>,
    keep_days: Option<i64>,
    check_updates: Option<bool>,
    #[serde(default)]
    email: toml::Table,
    #[serde(default)]
    sso: toml::Table,
    #[serde(default)]
    alerts: toml::Table,
    #[serde(default)]
    export: toml::Table,
    #[serde(default)]
    archive: toml::Table,
}

fn default_listen() -> String {
    "127.0.0.1:4100".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Auth {
    None,
    Bearer,
    XApiKey,
    /// The `api-key` header, as Azure wants it.
    ApiKey,
    /// The key is a Google service account, which gets short-lived tokens.
    Google,
    /// The person's own account: their coding agent's sign-in, or else the one from `meterhouse login`.
    SignIn,
    /// The person's own Claude login, sent by Claude Code. Forwarded, never stored.
    ClaudeLogin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Billing {
    Metered,
    Seat,
}

/// Dollars per million tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_write_1h: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tier {
    pub min_prompt_tokens: i64,
    #[serde(flatten)]
    pub price: Price,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelPrice {
    #[serde(flatten)]
    pub price: Price,
    #[serde(default)]
    pub tiers: Vec<Tier>,
}

/// Where a provider lists its models, and where in each entry the prices are (JSON pointers).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub url: String,
    /// Keep only models starting with this, and remove it from their names.
    pub strip_prefix: Option<String>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub cache_read: Option<String>,
    pub cache_write: Option<String>,
    pub tiers: Option<String>,
    #[serde(default = "one")]
    pub per_tokens: u32,
}

fn one() -> u32 {
    1
}

fn yes() -> bool {
    true
}

fn metered() -> Billing {
    Billing::Metered
}

fn max_tokens() -> String {
    "max_tokens".into()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub title: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub base_url: String,
    pub auth: Auth,
    pub key_env: Option<String>,
    /// Where people sign in, for `auth = "sign-in"`. MCP servers say it themselves.
    pub sign_in_url: Option<String>,
    /// For MCP servers that only let in apps they know. The key is the client secret.
    pub client_id: Option<String>,
    /// Reports how much of a person's subscription is used.
    pub limits_url: Option<String>,
    #[serde(default = "metered")]
    pub billing: Billing,
    /// What it offers, and where after `base_url`.
    pub endpoints: HashMap<Api, String>,
    /// People can also use the rest of its API, under `/pass`. It shares one account, and files in it, between everyone.
    #[serde(default)]
    pub pass: bool,
    pub catalog: Option<Catalog>,
    #[serde(default)]
    pub models: BTreeMap<String, ModelPrice>,
    /// Its name on models.dev, which knows prices that providers do not publish themselves.
    pub models_dev: Option<String>,
    /// Use another provider's price list.
    pub prices_from: Option<String>,
    /// Price for models with no price of their own, such as everything on an on-prem server.
    pub default_price: Option<Price>,
    /// Unlisted models starting with one of these belong to this provider.
    #[serde(default)]
    pub model_prefixes: Vec<String>,
    /// Extra client headers this provider needs.
    #[serde(default)]
    pub forward_headers: Vec<String>,
    /// The provider's own cost figure in each response is what it charges.
    #[serde(default)]
    pub reports_cost: bool,

    // Used only when a request is translated between the two protocols.
    #[serde(default)]
    pub drop_params: Vec<String>,
    #[serde(default = "max_tokens")]
    pub max_tokens_field: String,
    pub reasoning_field: Option<String>,
    #[serde(default)]
    pub reasoning_effort: bool,

    /// From `key_env`, or else the key saved in the console. Several keys have spaces or lines between them.
    #[serde(skip)]
    pub key: Option<String>,
    /// Set in meterhouse.toml, so the console cannot change it.
    #[serde(skip)]
    pub in_file: bool,
    /// The key comes from the environment or secrets.env.
    #[serde(skip)]
    pub key_in_file: bool,
}

impl Provider {
    /// Why this provider cannot be used right now, if it cannot.
    pub fn problem(&self) -> Option<String> {
        if !self.enabled {
            return Some("off".into());
        }
        match (self.auth, &self.key, &self.key_env) {
            (Auth::Bearer | Auth::XApiKey | Auth::ApiKey | Auth::Google, None, Some(env)) => Some(format!("needs {env}")),
            (Auth::Bearer | Auth::XApiKey | Auth::ApiKey | Auth::Google, None, None) => Some("needs key_env".into()),
            (Auth::SignIn, ..) if self.sign_in_url.is_none() && !mcp::is_server(self) => Some("needs sign_in_url".into()),
            _ => None,
        }
    }

    pub fn url(&self, path: &str) -> String {
        if path.starts_with("http") {
            return path.into();
        }
        format!("{}{path}", self.base_url.trim_end_matches('/'))
    }
}

/// `KEY=value` lines. Real environment variables win.
#[derive(Clone, PartialEq)]
pub struct Secrets(HashMap<String, String>);

impl Secrets {
    fn load(path: &Path) -> Result<Self> {
        let pairs = read_if_present(path)?
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().into(), v.trim().trim_matches('"').into()))
            .collect();
        Ok(Self(pairs))
    }

    pub fn get(&self, name: &str) -> Option<String> {
        std::env::var(name)
            .ok()
            .or_else(|| self.0.get(name).cloned())
            .filter(|v| !v.is_empty())
    }
}

/// Both files are optional, because containers can be set up with environment variables alone.
fn read_if_present(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        result => result.with_context(|| format!("cannot read {}", path.display())),
    }
}

pub fn default_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".meterhouse/meterhouse.toml"));
    match home {
        Some(path) if path.exists() => path,
        _ => "/etc/meterhouse/meterhouse.toml".into(),
    }
}

/// meterhouse.toml and secrets.env as they are now.
#[derive(Clone, PartialEq)]
pub struct Files {
    path: PathBuf,
    text: String,
    secrets: Secrets,
}

impl Files {
    pub async fn read(path: &Path) -> Result<Self> {
        let mut secrets = Secrets::load(&path.with_file_name("secrets.env"))?;
        let mut text = read_if_present(path)?;
        let mut shared = shared::read(&secrets).await?;
        // What is on this server wins.
        if let Some(more) = shared.remove("meterhouse.toml") {
            let more = toml::from_str(&more).context("problem in the shared meterhouse.toml")?;
            let here = toml::from_str(&text).with_context(|| format!("problem in {}", path.display()))?;
            text = toml::to_string(&merge(more, here))?;
        }
        for (name, value) in shared {
            secrets.0.entry(name).or_insert(value);
        }
        Ok(Self { path: path.into(), text, secrets })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn database_url(&self) -> Result<String> {
        self.secrets
            .get("DATABASE_URL")
            .with_context(|| format!("DATABASE_URL is not set, and secrets.env next to {} does not have it", self.path.display()))
    }

    /// Encrypts secrets in the database.
    pub fn secret(&self) -> Option<String> {
        self.secrets.get("METERHOUSE_SECRET")
    }

    pub fn config(&self, saved: &Saved) -> Result<Config> {
        parse(&self.text, &self.secrets, saved).with_context(|| format!("problem in {}", self.path.display()))
    }
}

fn parse(text: &str, secrets: &Secrets, saved: &Saved) -> Result<Config> {
    let file: File = toml::from_str(text)?;
    let built_in = built_in()?;

    // Each layer wins over the one before: built in, saved in the console, meterhouse.toml.
    let mut tables: BTreeMap<String, toml::Table> =
        saved.providers.iter().map(|(name, p)| (name.clone(), p.settings.clone())).collect();
    for (name, table) in &file.providers {
        if name.contains('/') {
            bail!("provider name {name:?} cannot contain a slash");
        }
        let saved = tables.remove(name).unwrap_or_default();
        tables.insert(name.clone(), merge(saved, table.clone()));
    }
    for (name, table) in &mut tables {
        let base = match table.remove("template") {
            Some(t) => {
                let t = t.as_str().context("template must be text")?;
                built_in.get(t).cloned().with_context(|| format!("no template named {t:?}"))?
            }
            None => built_in.get(name).cloned().unwrap_or_default(),
        };
        *table = merge(base, std::mem::take(table));
    }
    for (name, table) in built_in {
        if !TEMPLATES.contains(&name.as_str()) {
            tables.entry(name).or_insert(table);
        }
    }

    let priced = saved.providers.iter().filter_map(|(name, p)| Some((name, p.settings.get("models")?.as_table()?)));
    let own_prices = priced.flat_map(|(name, models)| models.keys().map(|model| (name.clone(), model.clone()))).collect();
    let mut providers = BTreeMap::new();
    for (name, table) in tables {
        // Rules tell tools from models by this.
        if name == "tools" {
            bail!("a provider cannot be named tools");
        }
        let mut p: Provider =
            toml::Value::Table(table).try_into().with_context(|| format!("provider {name:?}"))?;
        p.key = p.key_env.as_deref().and_then(|env| secrets.get(env));
        p.key_in_file = p.key.is_some();
        p.key = p.key.or_else(|| saved.providers.get(&name)?.key.clone());
        if p.auth == Auth::None && p.key.is_some() {
            p.auth = Auth::Bearer;
        }
        p.in_file = file.providers.contains_key(&name);
        providers.insert(name, p);
    }
    for (route, Route { targets, .. }) in &file.routes {
        if targets.is_empty() {
            bail!("route {route:?} has no targets");
        }
        for target in targets {
            let known = target.split_once('/').is_some_and(|(p, _)| providers.contains_key(p));
            if !known {
                bail!("route {route:?}: {target:?} must be \"provider/model\" with a known provider");
            }
        }
    }
    let file_routes = file.routes.keys().cloned().collect();
    // A saved route can outlive its provider, and must not stop the program from starting.
    let mut routes = saved.routes.clone();
    for route in routes.values_mut() {
        route.targets.retain(|t| t.split_once('/').is_some_and(|(p, _)| providers.contains_key(p)));
    }
    routes.retain(|_, route| !route.targets.is_empty());
    routes.extend(file.routes);
    for rule in &file.rules {
        rule.check().with_context(|| format!("rule {:?}", rule.title))?;
    }
    let rules = file.rules.into_iter().chain(saved.rules.iter().cloned()).collect();
    let listen = secrets.get("METERHOUSE_LISTEN").unwrap_or(file.listen);

    let mut general = toml::Table::new();
    general.extend(secrets.get("METERHOUSE_URL").or(file.public_url).map(|v| ("public_url".into(), v.into())));
    general.extend(secrets.get("METERHOUSE_TIME_ZONE").or(file.time_zone).map(|v| ("time_zone".into(), v.into())));
    general.extend(file.keep_days.map(|v| ("keep_days".into(), v.into())));
    general.extend(file.check_updates.map(|v| ("check_updates".into(), v.into())));
    let sections = [("general", general), ("email", file.email), ("sso", file.sso), ("alerts", file.alerts), ("export", file.export), ("archive", file.archive)];
    let file_options: toml::Table = sections.into_iter().map(|(name, section)| (name.into(), section.into())).collect();
    let written = merge(saved.options.clone(), file_options.clone());
    let options = options::read(written.clone(), |name| secrets.get(name))?;
    let time_zone = Some(options.general.time_zone.clone()).filter(|z| !z.is_empty()).unwrap_or_else(|| "UTC".into());
    let public_url = match options.general.public_url.trim_end_matches('/') {
        "" if !file.https.domain.is_empty() => format!("https://{}", file.https.domain),
        "" => format!("http://{}", listen.replace("0.0.0.0", "localhost")),
        url => url.into(),
    };
    Ok(Config { own_prices, listen, https: file.https, public_url, providers, routes, file_routes, rules, time_zone, options, written, file_options })
}

pub fn is_built_in(name: &str) -> bool {
    BUILT_IN.contains(format!("{name}.toml")) && !TEMPLATES.contains(&name)
}

fn built_in() -> Result<BTreeMap<String, toml::Table>> {
    BUILT_IN
        .files()
        .map(|f| {
            let name = f.path().file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let text = f.contents_utf8().context("provider file is not UTF-8")?;
            let table = toml::from_str(text).with_context(|| format!("providers/{name}.toml"))?;
            Ok((name, table))
        })
        .collect()
}

fn merge(mut base: toml::Table, over: toml::Table) -> toml::Table {
    for (key, value) in over {
        let merged = match (base.remove(&key), value) {
            (Some(toml::Value::Table(a)), toml::Value::Table(b)) => toml::Value::Table(merge(a, b)),
            (_, v) => v,
        };
        base.insert(key, merged);
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets(pairs: &[(&str, &str)]) -> Secrets {
        Secrets(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    fn load(text: &str) -> Result<Config> {
        parse(text, &secrets(&[("MH_TEST_KEY", "k")]), &Saved::default())
    }

    #[test]
    fn the_file_wins_over_the_console() {
        let provider = |text: &str, key: &str| SavedProvider { settings: toml::from_str(text).unwrap(), key: Some(key.into()) };
        let route = |target: &str| Route { targets: vec![target.into()], ..Route::default() };
        let gpu = "template = \"vllm\"\nbase_url = \"http://saved/v1\"\ntitle = \"GPU\"";
        let saved = Saved {
            providers: [("gpu".into(), provider(gpu, "a")), ("openai".into(), provider("", "b"))].into(),
            routes: [("fast".into(), route("gpu/m")), ("gone".into(), route("removed/m"))].into(),
            ..Saved::default()
        };
        let file = "[providers.gpu]\nbase_url = \"http://file/v1\"\n[providers.openai]\nkey_env = \"MH_TEST_KEY\"";
        let c = parse(file, &secrets(&[("MH_TEST_KEY", "k")]), &saved).unwrap();
        let (gpu, openai) = (&c.providers["gpu"], &c.providers["openai"]);
        assert_eq!((gpu.base_url.as_str(), gpu.title.as_str(), gpu.in_file), ("http://file/v1", "GPU", true));
        assert_eq!((gpu.key.as_deref(), openai.key.as_deref()), (Some("a"), Some("k")));
        assert!(openai.key_in_file && !gpu.key_in_file);
        assert_eq!(c.routes.keys().collect::<Vec<_>>(), ["fast"]);
    }

    #[test]
    fn every_built_in_provider_loads_and_seats_start_off() {
        let c = load("").unwrap();
        for name in ["openai", "anthropic", "openrouter", "together", "verda", "vercel"] {
            assert!(c.providers[name].enabled, "{name}");
        }
        assert!(!c.providers["claude-seat"].enabled);
        assert!(!c.providers["opencode-go"].enabled);
        assert!(!c.providers.contains_key("vllm"), "templates are not providers");
    }

    #[test]
    fn two_servers_can_share_a_template() {
        let c = load(
            r#"
            [providers.gpu1]
            template = "vllm"
            base_url = "http://a:8000/v1"
            [providers.gpu2]
            template = "vllm"
            base_url = "http://b:8000/v1"
            endpoints.messages = "/messages"
            "#,
        )
        .unwrap();
        assert_eq!(c.providers["gpu1"].url("/models"), "http://a:8000/v1/models");
        assert!(!c.providers["gpu1"].endpoints.contains_key(&Api::Messages));
        let gpu2 = &c.providers["gpu2"].endpoints;
        assert!(gpu2.contains_key(&Api::Messages) && gpu2.contains_key(&Api::Chat));
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(load("[providers.x]\ntemplate = \"vllm\"").is_err(), "no base_url");
        assert!(load("[providers.openai]\nbase_ulr = \"x\"").is_err(), "typo");
        assert!(load("[routes]\nfast = [\"nowhere/m\"]").is_err(), "unknown provider");
    }

    #[test]
    fn providers_say_which_key_they_need() {
        let c = load("[providers.openai]\nkey_env = \"MH_TEST_KEY\"").unwrap();
        assert_eq!(c.providers["openai"].problem(), None);
        assert_eq!(c.providers["claude-seat"].problem().as_deref(), Some("off"));
    }
}
