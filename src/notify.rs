//! Emails, chat messages, and what is worth one.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, TimeDelta, Utc};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message as Mail, Tokio1Executor,
    message::{Mailbox, MultiPart},
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters},
    },
};
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::{
    config::Config,
    options::Email,
    people::Scope,
    report::{self, Filter, UsageRow},
    rules::{Each, Per, What, amount},
    server::App,
    store::Store,
};

pub struct Message {
    pub subject: String,
    pub lines: Vec<String>,
    /// What a button says, and where it leads.
    pub link: Option<(&'static str, String)>,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl Message {
    fn text(&self) -> String {
        let link = self.link.iter().map(|(_, url)| url.clone());
        self.lines.iter().cloned().chain(link).collect::<Vec<_>>().join("\n\n")
    }

    fn html(&self) -> String {
        let lines: String = self.lines.iter().map(|l| format!("<p style=\"margin:0 0 14px\">{}</p>", escape(l).replace('\n', "<br>"))).collect();
        let button = self.link.as_ref().map_or_else(String::new, |(label, url)| {
            let style = "display:inline-block;margin-top:6px;padding:10px 18px;border-radius:4px;background:#1a5fca;color:#fff;font-weight:600;text-decoration:none";
            format!("<a href=\"{}\" style=\"{style}\">{label}</a>", escape(url))
        });
        format!(
            "<div style=\"max-width:520px;margin:0 auto;padding:32px 24px;font:15px/1.5 -apple-system,Segoe UI,Roboto,sans-serif;color:#16202e\">\
             <h1 style=\"margin:0 0 16px;font-size:19px\">{}</h1>{lines}{button}</div>",
            escape(&self.subject)
        )
    }

    /// In the shape the service behind this address expects.
    fn json(&self, host: &str) -> Value {
        let bold = |mark: &str| format!("{mark}{}{mark}\n{}", self.subject, self.text());
        if host == "hooks.slack.com" {
            json!({"text": bold("*")})
        } else if host.ends_with("discord.com") {
            json!({"content": bold("**")})
        } else if host.ends_with(".office.com") || host.ends_with(".logic.azure.com") || host.ends_with(".api.powerplatform.com") {
            let mut body = vec![json!({"type": "TextBlock", "text": self.subject, "weight": "bolder", "size": "medium", "wrap": true})];
            body.extend(self.lines.iter().map(|l| json!({"type": "TextBlock", "text": l, "wrap": true})));
            let actions: Vec<Value> = self.link.iter().map(|(title, url)| json!({"type": "Action.OpenUrl", "title": title, "url": url})).collect();
            let card = json!({"type": "AdaptiveCard", "version": "1.4", "body": body, "actions": actions});
            json!({"type": "message", "attachments": [{"contentType": "application/vnd.microsoft.card.adaptive", "content": card}]})
        } else {
            json!({"title": self.subject, "text": self.lines.join("\n"), "link": self.link.as_ref().map(|(_, url)| url)})
        }
    }
}

async fn email(http: &reqwest::Client, settings: &Email, to: &str, message: &Message) -> Result<()> {
    ensure!(settings.is_on(), "email is not set up");
    let name = if settings.from_name.is_empty() { "Meterhouse" } else { &settings.from_name };
    let from = Mailbox::new(Some(name.into()), settings.from.parse().context("the sender's address is wrong")?);
    if !settings.postmark.is_empty() {
        let body = json!({"From": from.to_string(), "To": to, "Subject": message.subject, "TextBody": message.text(), "HtmlBody": message.html()});
        let request = http.post("https://api.postmarkapp.com/email").header("x-postmark-server-token", &settings.postmark);
        let reply = request.header("accept", "application/json").json(&body).timeout(Duration::from_secs(20)).send().await?;
        if !reply.status().is_success() {
            let reply: Value = reply.json().await.unwrap_or_default();
            bail!("Postmark: {}", reply["Message"].as_str().unwrap_or("the email was refused"));
        }
        return Ok(());
    }
    let mail = Mail::builder()
        .from(from)
        .to(to.parse().with_context(|| format!("{to:?} is not an email address"))?)
        .subject(&message.subject)
        .multipart(MultiPart::alternative_plain_html(message.text(), message.html()))?;
    let (host, port) = settings.smtp.rsplit_once(':').unwrap_or((&settings.smtp, "587"));
    let port: u16 = port.parse().context("the port of the mail server must be a number")?;
    let tls = TlsParameters::new(host.into())?;
    let tls = match port {
        465 => Tls::Wrapper(tls),
        587 => Tls::Required(tls),
        // Mail servers inside a company often have no encryption.
        _ => Tls::Opportunistic(tls),
    };
    let mut server = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host).port(port).tls(tls).timeout(Some(Duration::from_secs(20)));
    if !settings.user.is_empty() {
        server = server.credentials(Credentials::new(settings.user.clone(), settings.password.clone()));
    }
    server.build().send(mail).await.with_context(|| format!("{host} did not take the email"))?;
    Ok(())
}

/// `to` is an email address or a webhook.
pub async fn send(app: &App, to: &str, message: &Message) -> Result<()> {
    if !to.starts_with("http") {
        return email(&app.http, &app.config().options.email, to, message).await;
    }
    let url = reqwest::Url::parse(to)?;
    let body = message.json(url.host_str().unwrap_or_default());
    let reply = app.http.post(url).json(&body).timeout(Duration::from_secs(20)).send().await;
    // Webhook addresses are secret, so they stay out of messages and logs.
    let status = reply.map_err(|e| e.without_url())?.status();
    ensure!(status.is_success(), "the webhook answered with status {}", status.as_u16());
    Ok(())
}

async fn send_all(app: &App, to: &[String], message: &Message) {
    for to in to {
        if let Err(error) = send(app, to, message).await {
            let place = if to.starts_with("http") { "a webhook" } else { to };
            tracing::error!(error = format!("{error:#}"), subject = message.subject, "cannot notify {place}");
        }
    }
}

/// True the first time, and again after `until`. This also holds between several servers.
pub async fn first(db: &PgPool, name: &str, until: DateTime<Utc>) -> sqlx::Result<bool> {
    let sql = "INSERT INTO notices (name, until) VALUES ($1, $2)
               ON CONFLICT (name) DO UPDATE SET until = excluded.until WHERE notices.until <= now()";
    Ok(sqlx::query(sql).bind(name).bind(until).execute(db).await?.rows_affected() > 0)
}

/// A one-time link for choosing a password, sent by email if that is set up.
pub async fn invite(app: &App, id: i64, email: &str, new: bool) -> Result<(String, bool)> {
    let config = app.config();
    let sso = &config.options.sso;
    let passwords = !(sso.is_on() && sso.only);
    let link = if passwords { crate::people::invite(&app.store.pool, Some(id)).await? } else { "/".into() };
    let (subject, line) = match new {
        true => ("Join Meterhouse", "You can now use AI models through your company's Meterhouse. There you find your keys and usage."),
        false => ("Choose a new password", "Someone asked for a new password for your Meterhouse account. If it was not you, ignore this email."),
    };
    let mut lines = vec![line.to_string()];
    if passwords {
        lines.push("The link works once, for 7 days.".into());
    }
    let label = if passwords { "Choose a password" } else { "Sign in" };
    let message = Message { subject: subject.into(), lines, link: Some((label, format!("{}{link}", config.public_url))) };
    if !config.options.email.is_on() {
        return Ok((link, false));
    }
    let sent = send(app, email, &message).await;
    if let Err(error) = &sent {
        tracing::error!(error = format!("{error:#}"), "cannot send an invitation");
    }
    Ok((link, sent.is_ok()))
}

pub async fn watch_forever(app: &Arc<App>) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let config = app.config();
        for result in [limits(app, &config).await, failures(app, &config).await, reports(app, &config).await, clean(&app.store, &config).await] {
            if let Err(error) = result {
                tracing::error!(error = format!("{error:#}"), "a regular check failed");
            }
        }
    }
}

/// Budgets that are nearly or fully used.
async fn limits(app: &App, config: &Config) -> Result<()> {
    let alerts = &config.options.alerts;
    let db = &app.store.pool;
    if !alerts.limits || alerts.to.is_empty() && !(alerts.people && config.options.email.is_on()) {
        return Ok(());
    }
    for rule in config.rules.iter().filter(|r| r.enabled) {
        let What::Limit(limit) = &rule.what else { continue };
        // Short limits are there to be reached.
        if matches!(limit.per, Per::Minute | Per::Hour) || limit.amount <= 0.0 {
            continue;
        }
        let ends: DateTime<Utc> = sqlx::query_scalar("SELECT date_trunc($1, now(), $2) + ('1 ' || $1)::interval")
            .bind(limit.per.name()).bind(&config.time_zone).fetch_one(db).await?;
        for used in rule.used(db, &config.time_zone, None).await? {
            let share = used.used / limit.amount;
            let mut level = 0;
            for step in [80, 100] {
                // Someone who jumps past both hears only about the last.
                if share * 100.0 >= step as f64 && first(db, &format!("limit {} {} {} {step}", rule.identity(), limit.amount, used.name), ends).await? {
                    level = step;
                }
            }
            if level == 0 {
                continue;
            }
            let whose = match (limit.each, used.name.as_str()) {
                (Each::Together, _) if rule.who.is_empty() => "Everyone together".into(),
                (Each::Together, _) => rule.who.iter().map(|w| w.split_once(':').map_or(w.as_str(), |(_, name)| name)).collect::<Vec<_>>().join(", "),
                (Each::Key, key) => format!("Key {key}…"),
                (_, "") => "Requests without one".into(),
                (_, name) => name.to_string(),
            };
            let reached = if level == 100 { "reached" } else { "used 80% of" };
            let title = if rule.title.is_empty() { String::new() } else { format!(" ({})", rule.title) };
            let mut lines = vec![format!("{whose} {reached} the limit of {}{title}.", amount(limit))];
            if level == 100 && limit.then == crate::rules::Then::Stop {
                lines.push("Further requests are refused until it starts over, or until the limit is raised.".into());
            }
            let message = Message { subject: format!("{whose}: limit {}", if level == 100 { "reached" } else { "nearly reached" }), lines, link: Some(("Open Meterhouse", format!("{}/rules", config.public_url))) };
            send_all(app, &alerts.to, &message).await;
            if alerts.people && config.options.email.is_on() {
                let mut theirs: Vec<String> = match limit.each {
                    Each::Person => vec![used.name.clone()],
                    Each::Team => {
                        let sql = "SELECT u.email FROM users u JOIN teams t ON t.id = u.team_id WHERE t.name = $1 AND u.role = 'manager' AND u.disabled_at IS NULL";
                        sqlx::query_scalar(sql).bind(&used.name).fetch_all(db).await?
                    }
                    _ => vec![],
                };
                theirs.retain(|email| !alerts.to.contains(email));
                send_all(app, &theirs, &message).await;
            }
        }
    }
    Ok(())
}

/// Models that keep failing.
async fn failures(app: &App, config: &Config) -> Result<()> {
    if !config.options.alerts.failures || config.options.alerts.to.is_empty() {
        return Ok(());
    }
    for (provider, model) in app.health.failing() {
        if !first(&app.store.pool, &format!("failing {provider}/{model}"), Utc::now() + TimeDelta::hours(1)).await? {
            continue;
        }
        let sql = "SELECT error FROM requests WHERE provider = $1 AND model = $2 AND outcome = 'error' AND started_at > now() - interval '1 hour' ORDER BY id DESC LIMIT 1";
        let error: Option<Option<String>> = sqlx::query_scalar(sql).bind(&provider).bind(&model).fetch_optional(&app.store.pool).await?;
        let mut lines = vec!["The last requests to this model all failed. Model names with other models use those meanwhile.".into()];
        lines.extend(error.flatten().map(|e| format!("It says: {e}")));
        let link = format!("{}/requests?outcome=error&provider={provider}", config.public_url);
        send_all(app, &config.options.alerts.to, &Message { subject: format!("{provider}/{model} keeps failing"), lines, link: Some(("See the requests", link)) }).await;
    }
    Ok(())
}

fn dollars(nano: i64) -> String {
    format!("${:.2}", nano as f64 / 1e9)
}

async fn usage(db: &PgPool, by: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<UsageRow>> {
    report::usage(db, by, &Filter::between(from, to), Scope::default()).await
}

/// Last week or month, on the morning after it ended.
async fn reports(app: &App, config: &Config) -> Result<()> {
    let alerts = &config.options.alerts;
    if alerts.report.is_empty() || alerts.to.is_empty() {
        return Ok(());
    }
    let db = &app.store.pool;
    let sql = "SELECT s, s - ('1 ' || $1)::interval, s - ('2 ' || $1)::interval, to_char(s AT TIME ZONE $2, 'YYYY-MM-DD'), now() >= s + interval '8 hours'
               FROM date_trunc($1, now(), $2) AS s";
    let (to, from, before, day, due): (DateTime<Utc>, DateTime<Utc>, DateTime<Utc>, String, bool) =
        sqlx::query_as(sql).bind(&alerts.report).bind(&config.time_zone).fetch_one(db).await?;
    if !due || !first(db, &format!("report {} {day}", alerts.report), to + TimeDelta::days(60)).await? {
        return Ok(());
    }
    let Some(now) = usage(db, "", from, to).await?.pop() else { return Ok(()) };
    let now = now.metrics;
    let mut lines = vec![format!("{} requests cost {}. Subscription usage was worth another {}.", now.requests, dollars(now.cost_nanousd), dollars(now.seat_value_nanousd))];
    if let Some(old) = usage(db, "", before, from).await?.pop().filter(|o| o.metrics.cost_nanousd > 0) {
        let change = (now.cost_nanousd as f64 / old.metrics.cost_nanousd as f64 - 1.0) * 100.0;
        lines.push(format!("That is {:.0}% {} than the {} before.", change.abs(), if change < 0.0 { "less" } else { "more" }, alerts.report));
    }
    for (by, title) in [("team", "Teams"), ("user", "People"), ("model", "Models")] {
        let mut rows = usage(db, by, from, to).await?;
        rows.sort_by_key(|r| -r.metrics.cost_nanousd);
        let top: Vec<String> = rows.iter().filter(|r| r.metrics.cost_nanousd > 0 && r.name != "(none)").take(5).map(|r| format!("{}: {}", r.name, dollars(r.metrics.cost_nanousd))).collect();
        if !top.is_empty() {
            lines.push(format!("{title}\n{}", top.join("\n")));
        }
    }
    let subject = format!("AI usage last {}: {}", alerts.report, dollars(now.cost_nanousd));
    send_all(app, &alerts.to, &Message { subject, lines, link: Some(("Open Meterhouse", config.public_url.clone())) }).await;
    Ok(())
}

/// Deletes what was only to be kept for a while.
async fn clean(store: &Store, config: &Config) -> Result<()> {
    sqlx::query("DELETE FROM texts WHERE delete_at < now()").execute(&store.pool).await?;
    sqlx::query("DELETE FROM notices WHERE until < now()").execute(&store.pool).await?;
    let days = config.options.general.keep_days;
    if days > 0 {
        sqlx::query("DELETE FROM audit WHERE at < now() - make_interval(days => $1)").bind(days).execute(&store.pool).await?;
        // In parts, so a large clean-up never blocks new requests.
        let sql = "DELETE FROM requests WHERE id IN (SELECT id FROM requests WHERE started_at < now() - make_interval(days => $1) LIMIT 20000)";
        while sqlx::query(sql).bind(days).execute(&store.pool).await?.rows_affected() == 20000 {}
    }
    Ok(())
}
