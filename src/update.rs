//! Notices new versions of Meterhouse.

use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::server::App;

const LATEST: &str = "https://api.github.com/repos/lobirus/meterhouse/releases/latest";

pub async fn watch_forever(app: &App) {
    loop {
        if app.config().options.general.check_updates {
            match latest(&app.http).await {
                Ok(version) => *app.update.lock().unwrap() = Some(version).filter(|v| newer(v, env!("CARGO_PKG_VERSION"))),
                Err(error) => tracing::debug!(error = format!("{error:#}"), "cannot look for a new version"),
            }
        }
        tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
    }
}

async fn latest(http: &reqwest::Client) -> Result<String> {
    let request = http.get(LATEST).header("user-agent", "meterhouse").timeout(Duration::from_secs(30));
    let release: Value = request.send().await?.error_for_status()?.json().await?;
    Ok(release["tag_name"].as_str().context("no version")?.trim_start_matches('v').into())
}

fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|n| n.parse().unwrap_or(0)).collect::<Vec<u32>>();
    parts(a) > parts(b)
}

#[test]
fn versions_compare_as_numbers() {
    assert!(newer("0.10.0", "0.9.3") && newer("1.0.0", "0.9.0"));
    assert!(!newer("0.3.0", "0.3.0") && !newer("0.2.9", "0.3.0"));
}
