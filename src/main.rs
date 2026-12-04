mod accounts;
mod archive;
mod audit;
mod browser;
mod cache;
mod catalog;
mod cli;
mod config;
mod console;
mod google;
mod guard;
mod https;
mod mcp;
mod notify;
mod options;
mod people;
mod prompts;
mod proxy;
mod realtime;
mod report;
mod routing;
mod rules;
mod scim;
mod seal;
mod server;
mod shape;
mod shared;
mod settings;
mod sign_in;
mod sse;
mod sso;
mod store;
mod telemetry;
mod translate;
mod update;
mod usage;

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use clap::Parser;

use crate::{catalog::ModelList, config::Files, server::App, store::Store};

#[tokio::main]
async fn main() -> Result<()> {
    let cli = cli::Cli::parse();
    let files = Files::read(&cli.config.unwrap_or_else(config::default_path)).await?;
    let store = || async { Store::connect(&files.database_url()?, files.secret().as_deref()).await };
    match cli.command {
        cli::Command::Serve => serve(files.clone(), store).await,
        command => cli::run(command, files.path(), store().await?).await,
    }
}

async fn serve(files: Files, store: impl AsyncFnOnce() -> Result<Store>) -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "meterhouse=info".into());
    tracing_subscriber::fmt().json().flatten_event(true).with_env_filter(filter).init();

    let store = store().await?;
    let (records, writer) = store.writer();
    let (telemetry, traces) = telemetry::Telemetry::new();
    let app = Arc::new(App::new(files, store, records, telemetry).await?);
    let config = app.config();
    let listener = tokio::net::TcpListener::bind(&config.listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.listen))?;
    tracing::info!(address = config.listen, "Meterhouse is running");
    if people::needs_setup(&app.store.pool).await? {
        let link = people::invite(&app.store.pool, None).await?;
        tracing::info!("Set up Meterhouse in your browser: {}{link}", config.public_url);
    }

    let (ready, models_ready) = tokio::sync::oneshot::channel();
    let background = tokio::spawn({
        let app = app.clone();
        async move { tokio::join!(ModelList::refresh_forever(&app, ready), app.reload_forever(), notify::watch_forever(&app), update::watch_forever(&app), telemetry::export_forever(&app, traces), archive::save_forever(&app)) }
    });
    // Early requests wait for the model lists, but one unreachable provider cannot hold up the rest.
    let _ = tokio::time::timeout(Duration::from_secs(5), models_ready).await;

    let router = server::router(app.clone());
    let server = axum::serve(listener, router.clone().into_make_service_with_connect_info::<std::net::SocketAddr>()).with_graceful_shutdown(stop_signal());
    let server = async { server.await.map_err(anyhow::Error::from) };
    tokio::select! {
        result = async { tokio::try_join!(server, https::serve(&config.https, &app.store, router)) } => { result?; }
        // Long answers get a moment to finish, then the program stops anyway.
        _ = async { stop_signal().await; tokio::time::sleep(Duration::from_secs(20)).await } => {}
    }
    background.abort();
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
