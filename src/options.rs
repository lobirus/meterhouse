//! Settings that are not about models: email, single sign-on, alerts and what to send to other tools.
//!
//! Each section is a table in `meterhouse.toml`, or comes from the console, where the file wins.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::people::Role;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub general: General,
    pub email: Email,
    pub sso: Sso,
    pub alerts: Alerts,
    pub export: Export,
    pub archive: Archive,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    /// The address people use, when it differs from `listen`.
    pub public_url: String,
    /// Where days, weeks and months start.
    pub time_zone: String,
    /// Requests and the audit log are deleted after this many days. 0 keeps them.
    pub keep_days: i32,
    /// Asks GitHub once a day whether there is a newer version.
    pub check_updates: bool,
}

impl Default for General {
    fn default() -> Self {
        Self { public_url: String::new(), time_zone: String::new(), keep_days: 0, check_updates: true }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Email {
    /// The address emails come from.
    pub from: String,
    pub from_name: String,
    /// Such as `smtp.example.com:587`.
    pub smtp: String,
    pub user: String,
    pub password: String,
    /// A server token of postmarkapp.com, instead of SMTP.
    pub postmark: String,
}

impl Email {
    pub fn is_on(&self) -> bool {
        !(self.from.is_empty() || self.smtp.is_empty() && self.postmark.is_empty())
    }
}

/// Signs people in with OpenID Connect.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sso {
    /// Such as `https://login.microsoftonline.com/your-tenant/v2.0`.
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    /// On the button.
    pub title: String,
    /// People with these email domains can join by signing in. Others have to be added first.
    pub domains: Vec<String>,
    /// No passwords.
    pub only: bool,
    /// Where the sign-in lists someone's groups.
    pub groups_claim: String,
    /// Group to role.
    pub roles: BTreeMap<String, Role>,
    /// Group to team.
    pub teams: BTreeMap<String, String>,
}

impl Sso {
    pub fn is_on(&self) -> bool {
        !self.issuer.is_empty() && !self.client_id.is_empty()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Alerts {
    /// Email addresses, and webhooks of Slack, Microsoft Teams, Discord or anything else.
    pub to: Vec<String>,
    /// A budget is nearly or fully used.
    pub limits: bool,
    /// Also tells the person, or the managers of the team, whose budget it is.
    pub people: bool,
    /// A model keeps failing.
    pub failures: bool,
    /// `week` or `month`, or nothing for no report.
    pub report: String,
}

impl Default for Alerts {
    fn default() -> Self {
        Self { to: vec![], limits: true, people: true, failures: true, report: String::new() }
    }
}

/// OpenTelemetry, which Datadog, Grafana, Elastic, Splunk, Honeycomb, Langfuse and others read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Export {
    /// Such as `https://otel.example.com:4318`.
    pub otlp: String,
    /// One `Name: value` per line, for example to sign in.
    pub headers: String,
    /// Adds the email address of the person.
    pub people: bool,
}

/// Storage that works like Amazon S3, for a copy of all requests.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Archive {
    /// With the bucket, such as `https://s3.eu-central-1.amazonaws.com/my-bucket`.
    pub url: String,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
}

impl Archive {
    pub fn is_on(&self) -> bool {
        !self.url.is_empty() && !self.access_key.is_empty()
    }
}

/// Never shown again once saved.
pub const SECRETS: [&str; 5] = ["secret_key", "password", "postmark", "client_secret", "headers"];
pub const SAVED: &str = "(saved)";

/// `secret` finds the value behind a text such as `$SMTP_PASSWORD`.
pub fn read(mut sections: toml::Table, secret: impl Fn(&str) -> Option<String>) -> Result<Options> {
    for (name, section) in sections.iter_mut() {
        for (field, value) in section.as_table_mut().into_iter().flatten() {
            let values = match value {
                toml::Value::Array(values) => values.iter_mut().collect(),
                value => vec![value],
            };
            for value in values {
                if let Some(from) = value.as_str().and_then(|v| v.strip_prefix('$')) {
                    *value = secret(from).with_context(|| format!("{name}.{field} needs {from}, which is not set"))?.into();
                }
            }
        }
    }
    let options: Options = toml::Value::Table(sections).try_into()?;
    if !["", "week", "month"].contains(&options.alerts.report.as_str()) {
        bail!("alerts.report must be week or month");
    }
    for (name, url) in [("general.public_url", &options.general.public_url), ("sso.issuer", &options.sso.issuer), ("export.otlp", &options.export.otlp), ("archive.url", &options.archive.url)] {
        let valid = reqwest::Url::parse(url).is_ok_and(|u| u.has_host() && u.scheme().starts_with("http"));
        if !url.is_empty() && !valid {
            bail!("{name} must start with https:// or http://");
        }
    }
    Ok(options)
}
