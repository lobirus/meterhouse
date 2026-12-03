mod browser;
mod catalog;
mod config;
mod proxy;
mod server;
mod sign_in;
mod sse;
mod store;
mod translate;
mod usage;

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};

use crate::{server::App, store::Store};

/// Self-hosted AI gateway.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Settings file [default: ~/.meterhouse/meterhouse.toml or /etc/meterhouse/meterhouse.toml]
    #[arg(long, global = true, env = "METERHOUSE_CONFIG")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the gateway
    Serve,
    /// Create, list and revoke keys
    #[command(subcommand)]
    Key(Key),
    /// Show tokens and cost
    Usage {
        #[arg(long, value_enum, default_value = "user")]
        by: By,
        #[arg(long, default_value_t = 30)]
        days: i32,
        #[arg(long)]
        json: bool,
    },
    /// Show which providers are ready
    Providers,
    /// Use your own subscription by signing in to a provider in your browser
    Login(Account),
    /// End a sign-in
    Logout(Account),
}

#[derive(clap::Args)]
struct Account {
    provider: String,
    /// Whose sign-in it is. Not needed if only one person has keys.
    #[arg(long)]
    email: Option<String>,
}

#[derive(Subcommand)]
enum Key {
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

#[derive(Clone, Copy, ValueEnum)]
enum By {
    User,
    Project,
    Tag,
    Model,
    Provider,
    Key,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let config = config::load(&cli.config.unwrap_or_else(config::default_path))?;
    match cli.command {
        Command::Serve => serve(config).await,
        Command::Providers => {
            for (name, p) in &config.providers {
                println!("{name:<16} {:<28} {}", p.title, p.problem().unwrap_or_else(|| "ready".into()));
            }
            Ok(())
        }
        Command::Login(account) => {
            let (store, base, user, email) = sign_in_account(&config, &account).await?;
            sign_in::login(&server::http_client()?, &store.pool, &base, user, &account.provider).await?;
            println!("Signed in. Keys of {email} can now use {}/...", account.provider);
            Ok(())
        }
        Command::Logout(account) => {
            let (store, base, user, email) = sign_in_account(&config, &account).await?;
            match sign_in::logout(&server::http_client()?, &store.pool, &base, user, &account.provider).await? {
                true => println!("Signed out"),
                false => println!("{email} was not signed in"),
            }
            Ok(())
        }
        Command::Key(command) => {
            let store = Store::connect(&config.database_url).await?;
            match command {
                Key::Create { email, project } => {
                    println!("{}", store.create_key(&email, project.as_deref()).await?);
                    eprintln!("Save this key now. It cannot be shown again.");
                }
                Key::List => {
                    for k in store.keys().await? {
                        let state = match k.revoked_at {
                            Some(at) => format!("revoked {}", at.format("%Y-%m-%d")),
                            None => "active".into(),
                        };
                        let created = k.created_at.format("%Y-%m-%d");
                        let project = k.project.unwrap_or_else(|| "-".into());
                        println!("{}  {:<32} {project:<20} {created}  {state}", k.prefix, k.email);
                    }
                }
                Key::Revoke { prefix } => {
                    store.revoke_key(&prefix).await?;
                    println!("Revoked {prefix}");
                }
            }
            Ok(())
        }
        Command::Usage { by, days, json } => {
            let store = Store::connect(&config.database_url).await?;
            let by = by.to_possible_value().expect("every grouping has a name").get_name().to_owned();
            let rows = store.usage(&by, days).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
                return Ok(());
            }
            println!(
                "{:<36} {:>9} {:>12} {:>12} {:>12} {:>12} {:>12} {:>9}",
                by, "requests", "input", "cached", "output", "cost", "seat value", "unpriced"
            );
            let usd = |nano: i64| format!("${:.4}", nano as f64 / 1e9);
            for r in rows {
                println!(
                    "{:<36} {:>9} {:>12} {:>12} {:>12} {:>12} {:>12} {:>9}",
                    r.name, r.requests, r.input_tokens, r.cached_tokens, r.output_tokens,
                    usd(r.cost_nanousd), usd(r.seat_value_nanousd), r.unpriced
                );
            }
            Ok(())
        }
    }
}

async fn sign_in_account(config: &config::Config, account: &Account) -> Result<(Store, String, i64, String)> {
    let provider = config.providers.get(&account.provider).context("no provider has that name")?;
    if provider.auth != config::Auth::SignIn {
        anyhow::bail!("{} does not use a Meterhouse sign-in", provider.title);
    }
    if let Some(problem) = provider.problem() {
        anyhow::bail!("{} is not available: {problem}", provider.title);
    }
    let base = provider.sign_in_url.clone().context("sign_in_url is missing")?;
    let store = Store::connect(&config.database_url).await?;
    let (user, email) = store.person(account.email.as_deref()).await?;
    Ok((store, base, user, email))
}

async fn serve(config: config::Config) -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "meterhouse=info".into());
    tracing_subscriber::fmt().json().flatten_event(true).with_env_filter(filter).init();

    let store = Store::connect(&config.database_url).await?;
    let (records, writer) = store.writer();
    let listener = tokio::net::TcpListener::bind(&config.listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.listen))?;
    tracing::info!(address = config.listen, "Meterhouse is running");

    let app = Arc::new(App { config, store, records, models: Default::default(), http: server::http_client()? });
    let (ready, models_ready) = tokio::sync::oneshot::channel();
    let refresher = tokio::spawn({
        let app = app.clone();
        async move { app.models.refresh_forever(&app.config, &app.http, ready).await }
    });
    // Early requests wait for the model lists, but one unreachable provider cannot hold up the rest.
    let _ = tokio::time::timeout(Duration::from_secs(5), models_ready).await;

    let server = axum::serve(listener, server::router(app)).with_graceful_shutdown(stop_signal());
    tokio::select! {
        result = server => result?,
        // Long answers get a moment to finish, then the program stops anyway.
        _ = async { stop_signal().await; tokio::time::sleep(Duration::from_secs(20)).await } => {}
    }
    refresher.abort();
    let _ = tokio::time::timeout(Duration::from_secs(5), writer).await;
    Ok(())
}

async fn stop_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).expect("signals are available");
    tokio::select! {
        _ = term.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}
