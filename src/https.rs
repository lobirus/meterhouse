//! HTTPS, with a certificate from Let's Encrypt or with your own.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use axum::Router;
use axum_server::{Handle, tls_rustls::RustlsConfig};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use futures_util::StreamExt;
use rustls_acme::{
    AccountCache, AcmeConfig, CertCache,
    acme::LETS_ENCRYPT_PRODUCTION_DIRECTORY,
    futures_rustls::rustls::{ClientConfig, RootCertStore, crypto::ring},
};
use serde::Deserialize;

use crate::{stop_signal, store::Store};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Https {
    /// Gets and renews a certificate for this name, which has to lead to this server.
    pub domain: String,
    /// Files with a certificate of your own instead.
    pub certificate: String,
    pub private_key: String,
    pub listen: String,
    /// Who gives out certificates (ACME).
    pub directory: String,
}

impl Default for Https {
    fn default() -> Self {
        let (listen, directory) = ("0.0.0.0:443".into(), LETS_ENCRYPT_PRODUCTION_DIRECTORY.into());
        Self { domain: String::new(), certificate: String::new(), private_key: String::new(), listen, directory }
    }
}

/// Answers until the program stops. Without settings, there is nothing to do.
pub async fn serve(settings: &Https, store: &Store, app: Router) -> Result<()> {
    if settings.domain.is_empty() && settings.certificate.is_empty() {
        return Ok(());
    }
    let _ = ring::default_provider().install_default();
    let address: SocketAddr = settings.listen.parse().context("https.listen must be an address and a port, such as 0.0.0.0:443")?;
    let handle = Handle::new();
    tokio::spawn({
        let handle = handle.clone();
        async move {
            stop_signal().await;
            handle.graceful_shutdown(Some(Duration::from_secs(20)));
        }
    });
    let server = axum_server::bind(address).handle(handle);
    let app = app.into_make_service_with_connect_info::<SocketAddr>();
    tracing::info!(address = settings.listen, domain = settings.domain, "HTTPS is on");

    let done = if settings.certificate.is_empty() {
        server.acceptor(automatic(settings, store)?).serve(app).await
    } else {
        let files = || (settings.certificate.clone(), settings.private_key.clone());
        let config = RustlsConfig::from_pem_file(files().0, files().1).await.context("cannot read https.certificate and https.private_key")?;
        // Whatever renews the files does not have to restart anything.
        let (renewed, (certificate, key)) = (config.clone(), files());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3600)).await;
                if let Err(error) = renewed.reload_from_pem_file(&certificate, &key).await {
                    tracing::error!(%error, "still using the old certificate");
                }
            }
        });
        server.acceptor(axum_server::tls_rustls::RustlsAcceptor::new(config)).serve(app).await
    };
    done.with_context(|| format!("cannot listen on {}", settings.listen))
}

fn automatic(settings: &Https, store: &Store) -> Result<rustls_acme::axum::AxumAcceptor> {
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if roots.is_empty() {
        bail!("this server has no list of trusted certificates. Install ca-certificates");
    }
    let client = ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
    let mut state = AcmeConfig::new_with_client_config([&settings.domain], Arc::new(client))
        .directory(&settings.directory)
        .cache(Certificates(store.clone()))
        .state();
    let mut config = Arc::unwrap_or_clone(state.default_rustls_config());
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let acceptor = state.axum_acceptor(Arc::new(config));
    tokio::spawn(async move {
        while let Some(event) = state.next().await {
            match event {
                Ok(event) => tracing::info!(?event, "certificate"),
                Err(error) => tracing::error!(?error, "no certificate. The domain has to lead here, with port 443 open"),
            }
        }
    });
    Ok(acceptor)
}

/// In the database, so several servers share them and a restart asks for none.
struct Certificates(Store);

impl Certificates {
    async fn load(&self, name: String) -> Result<Option<Vec<u8>>> {
        let found: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM certificates WHERE name = $1").bind(name).fetch_optional(&self.0.pool).await?;
        found.map(|sealed| Ok(BASE64.decode(self.0.seal.open(&sealed)?)?)).transpose()
    }

    async fn save(&self, name: String, value: &[u8]) -> Result<()> {
        let sql = "INSERT INTO certificates (name, value) VALUES ($1, $2) ON CONFLICT (name) DO UPDATE SET value = excluded.value";
        sqlx::query(sql).bind(name).bind(self.0.seal.close(&BASE64.encode(value))).execute(&self.0.pool).await?;
        Ok(())
    }
}

#[async_trait]
impl CertCache for Certificates {
    type EC = anyhow::Error;

    async fn load_cert(&self, domains: &[String], directory: &str) -> Result<Option<Vec<u8>>> {
        self.load(format!("{} {directory}", domains.join(" "))).await
    }

    async fn store_cert(&self, domains: &[String], directory: &str, cert: &[u8]) -> Result<()> {
        self.save(format!("{} {directory}", domains.join(" ")), cert).await
    }
}

#[async_trait]
impl AccountCache for Certificates {
    type EA = anyhow::Error;

    async fn load_account(&self, _: &[String], directory: &str) -> Result<Option<Vec<u8>>> {
        self.load(format!("account {directory}")).await
    }

    async fn store_account(&self, _: &[String], directory: &str, account: &[u8]) -> Result<()> {
        self.save(format!("account {directory}"), account).await
    }
}
