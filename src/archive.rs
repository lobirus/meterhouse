//! Copies of all requests in your own storage, one file per hour, for data warehouses and for later.
//!
//! Amazon S3 and everything that works like it: Cloudflare R2, Google Cloud Storage, MinIO and others.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, TimeDelta, Utc};
use futures_util::TryStreamExt;
use reqwest::{Method, Url};
use ring::hmac;
use sha2::{Digest, Sha256};

use crate::{
    options::Archive,
    report::{ROW, RequestRow, TABLES},
    server::App,
};

pub async fn save_forever(app: &Arc<App>) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let config = app.config();
        if config.options.archive.is_on() {
            if let Err(error) = save(app, &config.options.archive).await {
                tracing::error!(error = format!("{error:#}"), "cannot save requests to the archive");
            }
        }
    }
}

/// Every hour of the last week that is not there yet.
async fn save(app: &App, archive: &Archive) -> Result<()> {
    let db = &app.store.pool;
    let sql = "SELECT h FROM generate_series(date_trunc('hour', now() - interval '7 days'), now() - interval '65 minutes', interval '1 hour') AS h
               WHERE NOT EXISTS (SELECT FROM notices WHERE name = 'archive ' || extract(epoch FROM h)::bigint) ORDER BY h";
    let hours: Vec<DateTime<Utc>> = sqlx::query_scalar(sql).fetch_all(db).await?;
    for hour in hours {
        let mut tx = db.begin().await?;
        // Others wait here until this one has saved it. If it fails, the next try starts over.
        let sql = "INSERT INTO notices (name, until) VALUES ($1, $2) ON CONFLICT DO NOTHING";
        let new = sqlx::query(sql).bind(format!("archive {}", hour.timestamp())).bind(hour + TimeDelta::days(9)).execute(&mut *tx).await?;
        if new.rows_affected() == 0 {
            continue;
        }
        // A request belongs to the hour it ended in, because nothing is written down before that.
        let sql = format!(
            "SELECT {ROW} {TABLES} WHERE r.started_at >= $1 - interval '1 day' AND r.started_at < $2
             AND r.started_at + r.duration_ms * interval '1 ms' >= $1 AND r.started_at + r.duration_ms * interval '1 ms' < $2 ORDER BY r.id"
        );
        let mut rows = sqlx::query_as::<_, RequestRow>(&sql).bind(hour).bind(hour + TimeDelta::hours(1)).fetch(db);
        let mut file = vec![];
        while let Some(row) = rows.try_next().await? {
            serde_json::to_writer(&mut file, &row)?;
            file.push(b'\n');
        }
        if !file.is_empty() {
            put(app, archive, &format!("requests/{}.jsonl", hour.format("%Y-%m-%d/%H")), file).await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

pub async fn test(app: &App) -> Result<()> {
    let archive = &app.config().options.archive;
    ensure!(archive.is_on(), "Say where to save requests first");
    put(app, archive, "test.txt", b"Meterhouse can write here.\n".to_vec()).await
}

async fn put(app: &App, archive: &Archive, name: &str, file: Vec<u8>) -> Result<()> {
    let url = Url::parse(&format!("{}/{name}", archive.url.trim_end_matches('/')))?;
    let hash = hex(&Sha256::digest(&file));
    let at = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let headers = [("x-amz-content-sha256", hash.as_str()), ("x-amz-date", &at)];
    let request = app.http.put(url.clone()).header("authorization", sign(archive, &Method::PUT, &url, &headers)).body(file);
    let request = headers.into_iter().fold(request, |request, (name, value)| request.header(name, value));
    let reply = request.timeout(Duration::from_secs(600)).send().await.map_err(reqwest::Error::without_url).context("cannot reach the storage")?;
    let status = reply.status();
    if !status.is_success() {
        let text = reply.text().await.unwrap_or_default();
        let reason = text.split_once("<Message>").and_then(|(_, rest)| rest.split("</Message>").next());
        bail!("the storage answered with {status}. {}", reason.unwrap_or_default());
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Amazon's "Signature Version 4". The headers are in alphabetical order, and all come after `host`.
fn sign(archive: &Archive, method: &Method, url: &Url, headers: &[(&str, &str)]) -> String {
    let find = |name: &str| headers.iter().find(|(n, _)| *n == name).map_or("", |(_, value)| value);
    let at = find("x-amz-date");
    let day = &at[..8];
    let region = if archive.region.is_empty() { "us-east-1" } else { &archive.region };
    let host = url.port().map_or_else(|| url.host_str().unwrap_or_default().to_string(), |port| format!("{}:{port}", url.host_str().unwrap_or_default()));
    let lines: String = std::iter::once(("host", host.as_str())).chain(headers.iter().copied()).map(|(name, value)| format!("{name}:{value}\n")).collect();
    let names = std::iter::once("host").chain(headers.iter().map(|(name, _)| *name)).collect::<Vec<_>>().join(";");
    let request = format!("{method}\n{}\n\n{lines}\n{names}\n{}", url.path(), find("x-amz-content-sha256"));
    let scope = format!("{day}/{region}/s3/aws4_request");
    let text = format!("AWS4-HMAC-SHA256\n{at}\n{scope}\n{}", hex(&Sha256::digest(request)));
    let mut key = format!("AWS4{}", archive.secret_key).into_bytes();
    for part in [day, region, "s3", "aws4_request", &text] {
        key = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &key), part.as_bytes()).as_ref().to_vec();
    }
    format!("AWS4-HMAC-SHA256 Credential={}/{scope},SignedHeaders={names},Signature={}", archive.access_key, hex(&key))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example in Amazon's documentation.
    #[test]
    fn signatures_are_right() {
        let archive = Archive {
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            ..Archive::default()
        };
        let empty = hex(&Sha256::digest(b""));
        let headers = [("range", "bytes=0-9"), ("x-amz-content-sha256", empty.as_str()), ("x-amz-date", "20130524T000000Z")];
        let url = Url::parse("https://examplebucket.s3.amazonaws.com/test.txt").unwrap();
        let signed = sign(&archive, &Method::GET, &url, &headers);
        assert!(signed.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"), "{signed}");
    }
}
