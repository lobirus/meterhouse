//! Single sign-on with OpenID Connect, which Microsoft Entra, Google, Okta, Keycloak and others speak.

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use chrono::Utc;
use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    config::Config,
    options::Sso,
    people::{self, Role},
    server::App,
    store::{hash, random_text},
};

#[derive(Deserialize)]
pub struct Issuer {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
}

/// Reads what the sign-in service says about itself.
pub async fn discover(app: &App, sso: &Sso) -> Result<Issuer> {
    ensure!(sso.is_on(), "single sign-on is not set up");
    let url = format!("{}/.well-known/openid-configuration", sso.issuer.trim_end_matches('/'));
    let found = async { app.http.get(&url).send().await?.error_for_status()?.json::<Issuer>().await }.await;
    let found = found.with_context(|| format!("cannot read {url}"))?;
    // With a shared issuer, anyone's organization could sign in as anyone.
    ensure!(same(&found.issuer, &sso.issuer), "this address is for {}, so use that one instead", found.issuer);
    Ok(found)
}

fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

fn redirect(config: &Config) -> String {
    format!("{}/api/sso/callback", config.public_url)
}

/// The page where someone signs in, and what this browser has to remember meanwhile.
pub async fn start(app: &App) -> Result<(String, String)> {
    let config = app.config();
    let sso = &config.options.sso;
    let issuer = discover(app, sso).await?;
    let (state, nonce, verifier) = (random_text(), random_text(), random_text() + &random_text());
    let challenge = BASE64.encode(hash(&verifier));
    let url = Url::parse_with_params(
        &issuer.authorization_endpoint,
        [
            ("response_type", "code"),
            ("client_id", &sso.client_id),
            ("redirect_uri", &redirect(&config)),
            ("scope", "openid email profile"),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ],
    )?;
    Ok((url.into(), format!("{state}.{nonce}.{verifier}")))
}

#[derive(Deserialize)]
pub struct Callback {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub state: String,
    pub error: Option<String>,
    pub error_description: Option<String>,
    /// Who sent the person back.
    pub iss: Option<String>,
}

/// A form as browsers send it, without empty fields.
pub fn form(fields: &[(&str, &str)]) -> String {
    let filled = fields.iter().filter(|(_, value)| !value.is_empty());
    let url = Url::parse_with_params("http://x", filled).expect("a valid address");
    url.query().unwrap_or_default().into()
}

/// Who came back from the sign-in page.
pub async fn finish(app: &App, back: Callback, remembered: &str) -> Result<i64> {
    let config = app.config();
    let sso = &config.options.sso;
    if let Some(error) = back.error {
        bail!("{}", back.error_description.unwrap_or(error));
    }
    let mut parts = remembered.split('.');
    let (Some(state), Some(nonce), Some(verifier)) = (parts.next(), parts.next(), parts.next()) else {
        bail!("this sign-in took too long or started at another address. Open {} and try again", config.public_url);
    };
    ensure!(state == back.state, "this sign-in was started elsewhere. Try again");

    let issuer = discover(app, sso).await?;
    let form = [
        ("grant_type", "authorization_code"),
        ("code", &back.code),
        ("redirect_uri", &redirect(&config)),
        ("client_id", &sso.client_id),
        ("client_secret", &sso.client_secret),
        ("code_verifier", verifier),
    ];
    let body = self::form(&form);
    let request = app.http.post(&issuer.token_endpoint).header("content-type", "application/x-www-form-urlencoded");
    let reply: Value = request.header("accept", "application/json").body(body).send().await?.json().await?;
    let Some(token) = reply["id_token"].as_str() else {
        bail!("{}", reply["error_description"].as_str().or(reply["error"].as_str()).unwrap_or("the sign-in service sent no identity"));
    };
    let person = check(sso, &issuer.issuer, nonce, token)?;
    join(app, sso, &person).await
}

struct Person {
    email: String,
    groups: Vec<String>,
}

/// The token came straight from the sign-in service over an encrypted connection, so its signature adds nothing.
fn check(sso: &Sso, issuer: &str, nonce: &str, token: &str) -> Result<Person> {
    let payload = token.split('.').nth(1).context("the sign-in service sent a damaged identity")?;
    let claims: Value = serde_json::from_slice(&BASE64.decode(payload.trim_end_matches('='))?)?;
    let text = |name: &str| claims[name].as_str().unwrap_or_default();
    let list = |name: &str| match &claims[name] {
        Value::String(one) => vec![one.clone()],
        Value::Array(all) => all.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    ensure!(same(text("iss"), issuer), "the identity is from {}, not {issuer}", text("iss"));
    ensure!(list("aud").contains(&sso.client_id), "the identity is for another app");
    ensure!(claims["exp"].as_i64().is_some_and(|at| at > Utc::now().timestamp()), "the identity has expired");
    ensure!(text("nonce") == nonce, "this sign-in was used before. Try again");
    ensure!(claims["email_verified"] != false && text("email_verified") != "false", "your email address is not confirmed yet");
    let mut email = text("email");
    // Microsoft leaves the address out by default. There, only administrators can change this name.
    if email.is_empty() && issuer.starts_with("https://login.microsoftonline.com/") {
        email = text("preferred_username");
    }
    ensure!(email.contains('@'), "the sign-in service did not say which email address you have");
    let groups = list(if sso.groups_claim.is_empty() { "groups" } else { &sso.groups_claim });
    Ok(Person { email: email.trim().to_lowercase(), groups })
}

/// Finds or adds the person, and gives them the role and team of their groups.
async fn join(app: &App, sso: &Sso, person: &Person) -> Result<i64> {
    let db = &app.store.pool;
    let id = match people::find(db, &person.email).await? {
        Some(id) => id,
        None => {
            let domain = person.email.rsplit('@').next().unwrap_or_default();
            let welcome = sso.domains.iter().any(|d| d.trim_start_matches('@').eq_ignore_ascii_case(domain));
            ensure!(welcome, "{} has no account here. Ask an administrator to add you", person.email);
            people::add(db, &person.email).await?
        }
    };
    let disabled: bool = sqlx::query_scalar("SELECT disabled_at IS NOT NULL FROM users WHERE id = $1").bind(id).fetch_one(db).await?;
    ensure!(!disabled, "your account is disabled. Ask an administrator");
    if !sso.roles.is_empty() {
        let has = |role: Role| sso.roles.iter().any(|(group, r)| *r == role && person.groups.contains(group));
        let role = [Role::Admin, Role::Viewer, Role::Manager].into_iter().find(|r| has(*r)).unwrap_or(Role::User);
        // Nobody can lock everyone out by changing a group.
        let last = "SELECT NOT EXISTS (SELECT FROM users WHERE role = 'admin' AND disabled_at IS NULL AND id <> $1)";
        if role == Role::Admin || !sqlx::query_scalar::<_, bool>(last).bind(id).fetch_one(db).await? {
            people::set_role(db, id, role).await?;
        }
    }
    if let Some((_, team)) = sso.teams.iter().find(|(group, _)| person.groups.contains(group)) {
        people::set_team(db, id, team).await?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_are_checked() {
        let sso = Sso { client_id: "app".into(), ..Sso::default() };
        let token = |change: &[(&str, Value)]| {
            let mut claims = serde_json::json!({"iss": "https://id.example.com", "aud": "app", "exp": 9999999999i64, "nonce": "n", "email": "Ana@Example.com", "groups": ["a"]});
            for (name, value) in change {
                claims[*name] = value.clone();
            }
            format!("x.{}.x", BASE64.encode(claims.to_string()))
        };
        let check = |change: &[(&str, Value)]| check(&sso, "https://id.example.com/", "n", &token(change));
        let person = check(&[]).unwrap();
        assert_eq!((person.email.as_str(), person.groups.len()), ("ana@example.com", 1));
        for bad in [("iss", "https://evil.example.com".into()), ("aud", "other".into()), ("exp", 1.into()), ("nonce", "old".into()), ("email_verified", false.into()), ("email", "".into())] {
            assert!(check(&[bad.clone()]).is_err(), "{bad:?}");
        }
    }
}
