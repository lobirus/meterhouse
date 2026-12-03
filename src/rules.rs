//! What people, teams, projects and keys may do.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, QueryBuilder};

use crate::{
    config::Billing,
    guard::Guard,
    report::TABLES,
    routing::Target,
    store::{Caller, Record},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// Where it is saved. Rules in meterhouse.toml have none, and the console cannot change them.
    #[serde(default, skip_deserializing)]
    pub id: Option<i64>,
    #[serde(default)]
    pub title: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Managers can change only what managers made.
    #[serde(default)]
    pub by_manager: bool,
    /// `team:Sales`, `person:ana@example.com`, `project:website` or `key:mh-abcd1234`. Empty means everyone.
    #[serde(default)]
    pub who: Vec<String>,
    /// Names such as `fast`, `openai/*` or `openai/gpt-5`, and tools such as `tools/github/*`. Empty means every model.
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(flatten)]
    pub what: What,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum What {
    /// At most this much.
    Limit(Limit),
    /// Only these models may be used.
    Allow,
    /// These models may not be used.
    Block,
    /// Looks through requests and answers.
    Guard(Guard),
    /// Gives the same answer again for the same request.
    Cache(Cache),
    /// Keeps the text of requests and answers.
    Keep(Keep),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cache {
    pub minutes: u64,
    #[serde(default)]
    pub each: Each,
    /// Also answers questions that mean the same. This model turns them into numbers to compare.
    #[serde(default)]
    pub embed: String,
    /// How close they have to be. 1 is the same.
    #[serde(default = "close")]
    pub similar: f64,
}

fn close() -> f64 {
    0.95
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keep {
    pub days: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    pub measure: Measure,
    pub amount: f64,
    #[serde(default)]
    pub per: Per,
    #[serde(default)]
    pub each: Each,
    /// Once it is reached.
    #[serde(default)]
    pub then: Then,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Measure {
    /// Dollars owed to providers. Seats do not count.
    Cost,
    Tokens,
    Requests,
    /// Requests at the same moment.
    Parallel,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Per {
    Minute,
    Hour,
    Day,
    Week,
    #[default]
    Month,
}

impl Per {
    pub fn name(self) -> &'static str {
        match self {
            Per::Minute => "minute",
            Per::Hour => "hour",
            Per::Day => "day",
            Per::Week => "week",
            Per::Month => "month",
        }
    }
}

/// Whether everyone in `who` shares the amount, or each gets it in full.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Each {
    #[default]
    Together,
    Team,
    Person,
    Project,
    Key,
}

impl Each {
    fn column(self) -> &'static str {
        match self {
            Each::Together => "''",
            Each::Team => "coalesce(t.name, '')",
            Each::Person => "u.email",
            Each::Project => "coalesce(p.name, '')",
            Each::Key => "k.prefix",
        }
    }

    pub fn of(self, caller: &Caller) -> String {
        match self {
            Each::Together => String::new(),
            Each::Team => caller.team.clone().unwrap_or_default(),
            Each::Person => caller.email.clone(),
            Each::Project => caller.project.clone().unwrap_or_default(),
            Each::Key => caller.key.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Then {
    #[default]
    Stop,
    /// Only tell the administrators.
    Warn,
}

/// What the names of tools start with, where models are named too.
pub const TOOLS: &str = "tools/";

/// `*` stands for any text.
pub fn matches(pattern: &str, text: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else { return pattern == text };
    let Some(mut text) = text.strip_prefix(start) else { return false };
    let mut parts = rest.split('*').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return text.ends_with(part);
        }
        match text.find(part) {
            Some(at) => text = &text[at + part.len()..],
            None => return false,
        }
    }
    true
}

impl Rule {
    pub fn check(&self) -> Result<()> {
        for who in &self.who {
            let known = who.split_once(':').is_some_and(|(kind, name)| {
                ["team", "person", "project", "key"].contains(&kind) && !name.is_empty()
            });
            if !known {
                bail!("{who:?} must be team:name, person:email, project:name or key:start");
            }
        }
        match &self.what {
            What::Limit(l) if !(l.amount >= 0.0 && l.amount.is_finite()) => bail!("the amount must be a number from 0 up"),
            What::Guard(guard) => guard.check(),
            What::Allow | What::Block if self.models.is_empty() => bail!("choose at least one model"),
            _ => Ok(()),
        }
    }

    pub fn is_for(&self, caller: &Caller) -> bool {
        let is = |who: &String| match who.split_once(':') {
            Some(("team", name)) => caller.team.as_deref() == Some(name),
            Some(("person", email)) => caller.email.eq_ignore_ascii_case(email),
            Some(("project", name)) => caller.project.as_deref() == Some(name),
            Some(("key", prefix)) => caller.key == prefix,
            _ => false,
        };
        self.enabled && (self.who.is_empty() || self.who.iter().any(is))
    }

    /// Whether `models` has this model, or the name it was asked for by.
    pub fn names(&self, requested: &str, target: &Target) -> bool {
        let target = format!("{}/{}", target.0, target.1);
        self.same_kind(requested).any(|m| matches(m, requested) || matches(m, &target))
    }

    /// Like `names`, but no models means all of them. Tools always have to be named.
    pub fn covers(&self, requested: &str, target: &Target) -> bool {
        self.models.is_empty() && !requested.starts_with(TOOLS) || self.names(requested, target)
    }

    /// A list of models says nothing about tools, and the other way round.
    fn same_kind(&self, requested: &str) -> impl Iterator<Item = &String> {
        let tool = requested.starts_with(TOOLS);
        self.models.iter().filter(move |m| m.starts_with(TOOLS) == tool)
    }

    /// Adds the conditions that find this rule's requests in the record.
    fn apply<'a>(&'a self, q: &mut QueryBuilder<'a, Postgres>) {
        let mut names: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (kind, name) in self.who.iter().filter_map(|w| w.split_once(':')) {
            names.entry(kind).or_default().push(if kind == "person" { name.to_lowercase() } else { name.into() });
        }
        if !names.is_empty() {
            q.push(" AND (false");
            for (kind, names) in names {
                let column = match kind {
                    "team" => "t.name",
                    "person" => "u.email",
                    "project" => "p.name",
                    _ => "k.prefix",
                };
                q.push(format!(" OR {column} = ANY(")).push_bind(names).push(")");
            }
            q.push(")");
        }
        if self.models.is_empty() {
            q.push(" AND r.api <> 'tools'");
        } else {
            let escape = |m: &String| m.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_").replace('*', "%");
            let like: Vec<String> = self.models.iter().map(escape).collect();
            q.push(" AND (r.requested_model LIKE ANY(").push_bind(like.clone());
            q.push(") OR r.provider || '/' || r.model LIKE ANY(").push_bind(like).push("))");
        }
    }

    /// The same for as long as the rule counts the same things.
    pub fn identity(&self) -> String {
        let What::Limit(l) = &self.what else { return String::new() };
        format!("{:?} {:?} {:?} {:?} {:?}", self.who, self.models, l.measure, l.per, l.each)
    }

    /// Who used how much in the current minute, day and so on, the highest first.
    pub async fn used(&self, db: &PgPool, zone: &str, only: Option<&str>) -> sqlx::Result<Vec<Used>> {
        let What::Limit(limit) = &self.what else { return Ok(vec![]) };
        let sum = match limit.measure {
            Measure::Cost => "coalesce(sum(r.cost_nanousd) FILTER (WHERE r.billing = 'metered'), 0)::float8 / 1e9",
            Measure::Tokens => {
                "coalesce(sum(coalesce(r.input_tokens, 0) + coalesce(r.output_tokens, 0)
                    + coalesce(r.cache_read_tokens, 0) + coalesce(r.cache_write_tokens, 0)), 0)::float8"
            }
            Measure::Requests => "count(*)::float8",
            Measure::Parallel => return Ok(vec![]),
        };
        let column = limit.each.column();
        let mut q = QueryBuilder::new(format!("SELECT {column} AS name, {sum} AS used {TABLES} WHERE r.started_at >= date_trunc("));
        q.push_bind(limit.per.name()).push(", now(), ").push_bind(zone).push(")");
        self.apply(&mut q);
        if let Some(only) = only {
            q.push(format!(" AND {column} = ")).push_bind(only);
        }
        // Requests that were refused here do not count.
        q.push(" AND r.attempts > 0 GROUP BY 1 ORDER BY 2 DESC LIMIT 500");
        q.build_query_as().fetch_all(db).await
    }
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Used {
    pub name: String,
    pub used: f64,
}

/// Every rule that names allowed models has to allow this one.
pub fn allowed(rules: &[&Rule], requested: &str, target: &Target) -> bool {
    rules.iter().all(|rule| match rule.what {
        What::Allow => rule.same_kind(requested).next().is_none() || rule.names(requested, target),
        What::Block => !rule.names(requested, target),
        _ => true,
    })
}

/// How much of every limit is used. Saved requests are counted in the database and the newest ones here,
/// so a limit holds without asking the database each time, and also with several servers.
#[derive(Default)]
pub struct Meters(Mutex<HashMap<(String, String), Meter>>);

struct Meter {
    saved: f64,
    new: f64,
    running: i64,
    counted: Instant,
    resets: DateTime<Utc>,
}

/// One request that is being answered.
pub struct Ticket {
    meters: Arc<Meters>,
    keys: Vec<(String, String)>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut meters = self.meters.0.lock().unwrap();
        for key in &self.keys {
            if let Some(meter) = meters.get_mut(key) {
                meter.running -= 1;
            }
        }
    }
}

/// A limit that is reached.
pub struct Reached {
    pub message: String,
    pub wait: i64,
}

pub fn amount(limit: &Limit) -> String {
    match limit.measure {
        Measure::Cost => format!("${} per {}", limit.amount, limit.per.name()),
        Measure::Tokens => format!("{} tokens per {}", limit.amount, limit.per.name()),
        Measure::Requests => format!("{} requests per {}", limit.amount, limit.per.name()),
        Measure::Parallel => format!("{} requests at a time", limit.amount),
    }
}

impl Meters {
    /// How much is used, and when it starts again.
    async fn read(&self, db: &PgPool, zone: &str, rule: &Rule, limit: &Limit, key: &Target) -> sqlx::Result<(f64, DateTime<Utc>)> {
        let fresh = Duration::from_secs(if limit.per == Per::Minute { 5 } else { 30 });
        let now = |m: &Meter| match limit.measure {
            Measure::Parallel => m.running as f64,
            Measure::Requests => m.saved + m.new + m.running as f64,
            _ => m.saved + m.new,
        };
        {
            let meters = self.0.lock().unwrap();
            if let Some(m) = meters.get(key).filter(|m| m.resets > Utc::now() && m.counted.elapsed() < fresh) {
                return Ok((now(m), m.resets));
            }
        }
        let (saved, resets) = match limit.measure {
            Measure::Parallel => (0.0, Utc::now() + Duration::from_secs(3600)),
            _ => {
                let resets = "SELECT date_trunc($1, now(), $2) + ('1 ' || $1)::interval";
                let resets = sqlx::query_scalar(resets).bind(limit.per.name()).bind(zone).fetch_one(db).await?;
                (rule.used(db, zone, Some(&key.1)).await?.first().map_or(0.0, |u| u.used), resets)
            }
        };
        let mut meters = self.0.lock().unwrap();
        let old = meters.remove(key);
        let running = old.map_or(0, |m| m.running);
        let meter = Meter { saved, new: 0.0, running, counted: Instant::now(), resets };
        let used = now(&meter);
        meters.insert(key.clone(), meter);
        Ok((used, resets))
    }

    /// The first limit that keeps this request from this model.
    pub async fn check(&self, db: &PgPool, zone: &str, rules: &[&Rule], caller: &Caller, requested: &str, target: &Target) -> sqlx::Result<Option<Reached>> {
        for rule in rules {
            let What::Limit(limit) = &rule.what else { continue };
            if limit.then == Then::Warn || !rule.covers(requested, target) {
                continue;
            }
            let key = (rule.identity(), limit.each.of(caller));
            let (used, resets) = self.read(db, zone, rule, limit, &key).await?;
            if used >= limit.amount {
                let name = if rule.title.is_empty() { String::new() } else { format!(" ({})", rule.title) };
                let wait = (resets - Utc::now()).num_seconds().max(1);
                let parallel = limit.measure == Measure::Parallel;
                let until = if parallel { "Try again in a moment".into() } else { format!("It starts again {} UTC", resets.format("%Y-%m-%d %H:%M")) };
                let message = format!("You have reached a limit of {}{name}. {until}", amount(limit));
                return Ok(Some(Reached { message, wait: if parallel { 1 } else { wait } }));
            }
        }
        Ok(None)
    }

    /// Counts a request as running until the ticket is gone.
    pub fn start(self: &Arc<Self>, rules: &[&Rule], caller: &Caller, requested: &str, target: &Target) -> Ticket {
        let mut meters = self.0.lock().unwrap();
        let mut keys = vec![];
        for rule in rules.iter().filter(|r| r.covers(requested, target)) {
            let What::Limit(limit) = &rule.what else { continue };
            let key = (rule.identity(), limit.each.of(caller));
            if let Some(meter) = meters.get_mut(&key).filter(|_| !keys.contains(&key)) {
                meter.running += 1;
                keys.push(key);
            }
        }
        Ticket { meters: self.clone(), keys }
    }

    /// Adds a finished request, until the database has it.
    pub fn add(&self, rules: &[&Rule], record: &Record) {
        let mut meters = self.0.lock().unwrap();
        let target = (record.provider.clone(), record.model.clone());
        let mut done = vec![];
        for rule in rules.iter().filter(|r| r.covers(&record.requested_model, &target)) {
            let What::Limit(limit) = &rule.what else { continue };
            let key = (rule.identity(), limit.each.of(&record.caller));
            let Some(meter) = meters.get_mut(&key).filter(|_| !done.contains(&key)) else { continue };
            meter.new += match limit.measure {
                Measure::Cost if record.billing == Billing::Metered => record.cost_nanousd.unwrap_or(0) as f64 / 1e9,
                Measure::Tokens => (record.usage.prompt() + record.usage.output.unwrap_or(0)) as f64,
                Measure::Requests => 1.0,
                _ => 0.0,
            };
            done.push(key);
        }
        meters.retain(|_, m| m.running > 0 || m.resets > Utc::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        for (pattern, text, expected) in [
            ("a", "a", true), ("a", "ab", false), ("*", "", true), ("openai/*", "openai/gpt-5", true),
            ("*gpt*", "openai/gpt-5", true), ("*/gpt", "openai/gpt-5", false), ("a*b*c", "a1b2c", true),
            ("a*b*c", "a1c2b", false), ("ab*b", "ab", false),
        ] {
            assert_eq!(matches(pattern, text), expected, "{pattern} {text}");
        }
    }

    #[test]
    fn rules_read_from_toml() {
        let rule: Rule = toml::from_str("kind = \"limit\"\nwho = [\"team:Sales\"]\nmeasure = \"cost\"\namount = 50").unwrap();
        let What::Limit(l) = &rule.what else { panic!() };
        assert_eq!((l.per, l.each, l.then, rule.enabled), (Per::Month, Each::Together, Then::Stop, true));
        assert!(rule.check().is_ok());
        assert!(toml::from_str::<Rule>("kind = \"allow\"").unwrap().check().is_err(), "no models");
    }
}
