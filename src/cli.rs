//! Everything the console can do, for scripts and servers.

use std::{
    io::{Read, stdin},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use chrono::{TimeDelta, Utc};
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::{
    browser,
    people::{self, Role, Scope},
    report::{self, Filter, UsageRow},
    routing::{self, Pick},
    server, settings, sign_in,
    store::Store,
};

/// Self-hosted AI gateway.
#[derive(Parser)]
#[command(version)]
pub struct Cli {
    /// Settings file [default: ~/.meterhouse/meterhouse.toml or /etc/meterhouse/meterhouse.toml]
    #[arg(long, global = true, env = "METERHOUSE_CONFIG")]
    pub config: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Run the gateway
    Serve,
    /// Show the link that sets up Meterhouse in the browser
    Setup,
    /// Manage people
    #[command(subcommand)]
    User(User),
    /// Create, list and revoke keys
    #[command(subcommand)]
    Key(Key),
    /// Connect model providers
    #[command(subcommand)]
    Provider(Provider),
    /// Name the models people can ask for
    #[command(subcommand)]
    Route(Route),
    /// Use your own subscription by signing in to a provider in your browser
    Login(Login),
    /// End a sign-in
    Logout(Login),
    /// Show tokens and cost
    Usage {
        #[arg(long, value_enum, default_value = "user")]
        by: By,
        #[arg(long, default_value_t = 30)]
        days: i32,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub enum User {
    /// Add a person and show a link where they choose a password. Also replaces a forgotten password.
    Add {
        email: String,
        #[arg(long, value_enum)]
        role: Option<Role>,
        /// The team is created if needed
        #[arg(long)]
        team: Option<String>,
        /// Set the password from standard input instead
        #[arg(long)]
        password_stdin: bool,
    },
    List,
    /// Stop someone's keys and sign them out
    Disable { email: String },
    Enable { email: String },
}

#[derive(Subcommand)]
pub enum Key {
    /// Create a key for a person. It is shown once.
    Create {
        email: String,
        #[arg(long)]
        project: Option<String>,
    },
    List,
    /// Revoke a key by the first characters shown in the list
    Revoke { prefix: String },
}

#[derive(Subcommand)]
pub enum Provider {
    /// Show which providers are ready
    List,
    /// Change a provider, or add your own with --template and --url
    Set(Box<ProviderSet>),
    /// Forget what was saved for a provider
    Remove { name: String },
}

#[derive(Args)]
pub struct ProviderSet {
    name: String,
    /// vllm, sglang or generic
    #[arg(long)]
    template: Option<String>,
    /// For example http://gpu1:8000/v1
    #[arg(long)]
    url: Option<String>,
    #[arg(long)]
    title: Option<String>,
    /// true or false
    #[arg(long)]
    enabled: Option<bool>,
    /// Read the API key from standard input
    #[arg(long)]
    key_stdin: bool,
}

#[derive(Subcommand)]
pub enum Route {
    List,
    /// Try these provider/model targets in order when someone asks for this name
    Set {
        name: String,
        #[arg(required = true)]
        targets: Vec<String>,
        #[arg(long, value_enum, default_value = "order")]
        pick: Pick,
        /// With --pick balance, how much each target gets, such as 3,1
        #[arg(long, value_delimiter = ',')]
        weights: Vec<u32>,
        /// Try the next target after this many seconds without an answer
        #[arg(long)]
        timeout: Option<u64>,
    },
    Remove { name: String },
}

#[derive(Args)]
pub struct Login {
    provider: String,
    /// Whose sign-in it is. Not needed if there is only one person.
    #[arg(long)]
    email: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum By {
    User,
    Team,
    Project,
    Tag,
    Model,
    Provider,
    Key,
}

fn read_secret() -> Result<String> {
    let mut text = String::new();
    stdin().read_to_string(&mut text)?;
    let text = text.trim_end_matches(['\r', '\n']).to_string();
    if text.is_empty() {
        bail!("nothing was sent on standard input");
    }
    Ok(text)
}

pub async fn run(command: Command, path: &Path, store: Store) -> Result<()> {
    let config = settings::config(&store, path).await?;
    let db = &store.pool;
    match command {
        Command::Serve => unreachable!("handled by main"),
        Command::Setup => {
            if !people::needs_setup(db).await? {
                bail!("Meterhouse is already set up. For a new password: meterhouse user add you@example.com");
            }
            println!("{}{}", config.public_url, people::invite(db, None).await?);
        }
        Command::User(User::Add { email, role, team, password_stdin }) => {
            // Read first, so a mistake does not leave a half-made person behind.
            let password = password_stdin.then(read_secret).transpose()?;
            let id = people::add(db, &email).await?;
            if let Some(role) = role {
                people::set_role(db, id, role).await?;
            }
            if let Some(team) = team {
                people::set_team(db, id, &team).await?;
            }
            match password {
                Some(password) => people::set_password(db, id, &password).await?,
                None => println!("{}{}", config.public_url, people::invite(db, Some(id)).await?),
            }
        }
        Command::User(User::List) => {
            for p in people::list(db, Scope::default()).await? {
                let state = match (p.disabled_at, p.joined) {
                    (Some(_), _) => "disabled",
                    (None, true) => "active",
                    (None, false) => "no password yet",
                };
                let role = p.role.to_possible_value().expect("every role has a name").get_name().to_owned();
                let team = p.team.unwrap_or_else(|| "-".into());
                println!("{:<36} {role:<8} {team:<20} {:>3} keys  {state}", p.email, p.keys);
            }
        }
        Command::User(User::Disable { email }) => {
            people::set_disabled(db, store.person(Some(&email)).await?.0, true).await?
        }
        Command::User(User::Enable { email }) => {
            people::set_disabled(db, store.person(Some(&email)).await?.0, false).await?
        }
        Command::Key(Key::Create { email, project }) => {
            println!("{}", store.create_key(&email, project.as_deref()).await?);
            eprintln!("Save this key now. It cannot be shown again.");
        }
        Command::Key(Key::List) => {
            for k in store.keys(Scope::default()).await? {
                let state = match k.revoked_at {
                    Some(at) => format!("revoked {}", at.format("%Y-%m-%d")),
                    None => "active".into(),
                };
                let created = k.created_at.format("%Y-%m-%d");
                let project = k.project.unwrap_or_else(|| "-".into());
                println!("{}  {:<32} {project:<20} {created}  {state}", k.prefix, k.email);
            }
        }
        Command::Key(Key::Revoke { prefix }) => {
            store.revoke_key(&prefix, Scope::default()).await?;
            println!("Revoked {prefix}");
        }
        Command::Provider(Provider::List) => {
            for (name, p) in &config.providers {
                println!("{name:<16} {:<28} {}", p.title, p.problem().unwrap_or_else(|| "ready".into()));
            }
        }
        Command::Provider(Provider::Set(set)) => {
            let mut table = toml::Table::new();
            let texts = [("template", set.template), ("base_url", set.url), ("title", set.title)];
            table.extend(texts.into_iter().filter_map(|(name, value)| Some((name.to_string(), value?.into()))));
            table.extend(set.enabled.map(|on| ("enabled".to_string(), on.into())));
            let key = set.key_stdin.then(read_secret).transpose()?;
            settings::change_provider(&store, path, &set.name, table, key.as_deref()).await?;
            let p = &settings::config(&store, path).await?.providers[&set.name];
            println!("{}: {}", set.name, p.problem().unwrap_or_else(|| "ready".into()));
        }
        Command::Provider(Provider::Remove { name }) => settings::remove_provider(&store, &name).await?,
        Command::Route(Route::List) => {
            for (name, route) in &config.routes {
                println!("{name:<16} {}", route.targets.join(", "));
            }
        }
        Command::Route(Route::Set { name, targets, pick, weights, timeout }) => {
            settings::set_route(&store, path, &name, &routing::Route { targets, pick, weights, timeout }).await?
        }
        Command::Route(Route::Remove { name }) => settings::set_route(&store, path, &name, &routing::Route::default()).await?,
        Command::Login(login) => {
            let provider = config.providers.get(&login.provider).context("no provider has that name")?;
            let account = sign_in::Account::new(&login.provider, provider)?;
            let (user, email) = store.person(login.email.as_deref()).await?;
            let http = server::http_client()?;
            let pending = account.start(&http).await?;
            println!("Open this link in the browser where you use this account, and approve code {}:", pending.code);
            println!("{}", pending.link);
            browser::offer(&pending.link)?;
            println!("Waiting for your approval...");
            account.finish(&http, &store, user, pending).await?;
            println!("Signed in. Keys of {email} can now use {}/...", login.provider);
        }
        Command::Logout(login) => {
            let provider = config.providers.get(&login.provider).context("no provider has that name")?;
            let account = sign_in::Account::new(&login.provider, provider)?;
            let (user, email) = store.person(login.email.as_deref()).await?;
            match account.end(&server::http_client()?, &store, user).await? {
                true => println!("Signed out"),
                false => println!("{email} was not signed in"),
            }
        }
        Command::Usage { by, days, json } => {
            let by = by.to_possible_value().expect("every grouping has a name").get_name().to_owned();
            let rows = report::usage(db, &by, &Filter::since(Utc::now() - TimeDelta::days(days.into())), Scope::default()).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
                return Ok(());
            }
            println!(
                "{:<36} {:>9} {:>12} {:>12} {:>12} {:>12} {:>12} {:>9}",
                by, "requests", "input", "cached", "output", "cost", "seat value", "unpriced"
            );
            let usd = |nano: i64| format!("${:.4}", nano as f64 / 1e9);
            for UsageRow { name, metrics: m } in rows {
                println!(
                    "{:<36} {:>9} {:>12} {:>12} {:>12} {:>12} {:>12} {:>9}",
                    name, m.requests, m.input_tokens, m.cache_read_tokens + m.cache_write_tokens, m.output_tokens,
                    usd(m.cost_nanousd), usd(m.seat_value_nanousd), m.unpriced
                );
            }
        }
    }
    Ok(())
}
