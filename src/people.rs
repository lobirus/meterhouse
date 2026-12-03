//! People, their passwords and their console sessions.

use anyhow::{Context, Result, bail};
use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgExecutor, PgPool};
use tokio::task::block_in_place;

use crate::store::{hash, random_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Role {
    Admin,
    /// Sees everything and changes nothing.
    Viewer,
    /// Sees and limits their own team.
    Manager,
    User,
}

/// Whose data someone may see. Nothing set means everyone's.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scope {
    pub user: Option<i64>,
    pub team: Option<i64>,
}

/// Someone signed in to the console.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Me {
    pub id: i64,
    pub email: String,
    pub role: Role,
    pub team_id: Option<i64>,
    pub team: Option<String>,
}

impl Me {
    pub fn scope(&self) -> Scope {
        match (self.role, self.team_id) {
            (Role::Admin | Role::Viewer, _) => Scope::default(),
            (Role::Manager, Some(team)) => Scope { team: Some(team), user: None },
            _ => Scope { user: Some(self.id), team: None },
        }
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Team {
    pub id: i64,
    pub name: String,
    pub people: i64,
    pub created_at: DateTime<Utc>,
}

pub async fn teams(db: &PgPool, scope: Scope) -> sqlx::Result<Vec<Team>> {
    let sql = "SELECT t.id, t.name, t.created_at, (SELECT count(*) FROM users u WHERE u.team_id = t.id) AS people FROM teams t
               WHERE ($1 IS NULL OR t.id = (SELECT team_id FROM users WHERE id = $1)) AND ($2 IS NULL OR t.id = $2) ORDER BY t.name";
    sqlx::query_as(sql).bind(scope.user).bind(scope.team).fetch_all(db).await
}

/// Puts someone in a team, which is created if needed. An empty name takes them out.
pub async fn set_team(db: &PgPool, person: i64, team: &str) -> Result<()> {
    let team = match team.trim() {
        "" => None,
        name => Some(add_team(db, name).await?),
    };
    changed(sqlx::query("UPDATE users SET team_id = $2 WHERE id = $1").bind(person).bind(team).execute(db).await?)
}

pub async fn add_team(db: &PgPool, name: &str) -> Result<i64> {
    let name = name.trim();
    if name.is_empty() {
        bail!("the team needs a name");
    }
    let sql = "INSERT INTO teams (name) VALUES ($1) ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id";
    Ok(sqlx::query_scalar(sql).bind(name).fetch_one(db).await?)
}

/// Returns the old name.
pub async fn rename_team(db: &PgPool, id: i64, name: &str) -> Result<String> {
    if name.trim().is_empty() {
        bail!("the team needs a name");
    }
    let old: Option<String> = sqlx::query_scalar("SELECT name FROM teams WHERE id = $1").bind(id).fetch_optional(db).await?;
    let taken = sqlx::query("UPDATE teams SET name = trim($2) WHERE id = $1").bind(id).bind(name).execute(db).await;
    match taken {
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => bail!("another team has that name"),
        result => result?,
    };
    old.context("no such team")
}

pub async fn remove_team(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM teams WHERE id = $1").bind(id).execute(db).await.map(|_| ())
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Person {
    pub id: i64,
    pub email: String,
    pub role: Role,
    pub team: Option<String>,
    pub created_at: DateTime<Utc>,
    pub disabled_at: Option<DateTime<Utc>>,
    /// False until they have used their invitation.
    pub joined: bool,
    pub keys: i64,
}

/// Finds or creates a person.
pub async fn add(db: impl PgExecutor<'_>, email: &str) -> Result<i64> {
    let email = email.trim().to_lowercase();
    if !email.split_once('@').is_some_and(|(name, domain)| !name.is_empty() && !domain.is_empty()) {
        bail!("{email:?} is not an email address");
    }
    // DO UPDATE so that RETURNING also works when the row already exists.
    let sql = "INSERT INTO users (email) VALUES ($1) ON CONFLICT (email) DO UPDATE SET email = excluded.email RETURNING id";
    Ok(sqlx::query_scalar(sql).bind(email).fetch_one(db).await?)
}

pub async fn find(db: &PgPool, email: &str) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar("SELECT id FROM users WHERE email = lower(trim($1))").bind(email).fetch_optional(db).await
}

pub async fn list(db: &PgPool, scope: Scope) -> sqlx::Result<Vec<Person>> {
    sqlx::query_as(
        "SELECT u.id, u.email, u.role, t.name AS team, u.created_at, u.disabled_at, u.password_hash IS NOT NULL AS joined,
            (SELECT count(*) FROM api_keys k WHERE k.user_id = u.id AND k.revoked_at IS NULL) AS keys
         FROM users u LEFT JOIN teams t ON t.id = u.team_id
         WHERE ($1 IS NULL OR u.id = $1) AND ($2 IS NULL OR u.team_id = $2) ORDER BY u.email",
    )
    .bind(scope.user)
    .bind(scope.team)
    .fetch_all(db)
    .await
}

pub async fn set_role(db: &PgPool, id: i64, role: Role) -> Result<()> {
    changed(sqlx::query("UPDATE users SET role = $2 WHERE id = $1").bind(id).bind(role).execute(db).await?)
}

/// Disabling someone stops their keys and signs them out.
pub async fn set_disabled(db: &PgPool, id: i64, disabled: bool) -> Result<()> {
    let sql = "UPDATE users SET disabled_at = CASE WHEN $2 THEN now() END WHERE id = $1";
    changed(sqlx::query(sql).bind(id).bind(disabled).execute(db).await?)?;
    if disabled {
        sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(id).execute(db).await?;
    }
    Ok(())
}

fn changed(done: sqlx::postgres::PgQueryResult) -> Result<()> {
    match done.rows_affected() {
        0 => bail!("no such person"),
        _ => Ok(()),
    }
}

/// True until the first administrator has chosen a password.
pub async fn needs_setup(db: &PgPool) -> sqlx::Result<bool> {
    let sql = "SELECT NOT EXISTS (SELECT FROM users WHERE role = 'admin' AND password_hash IS NOT NULL)";
    sqlx::query_scalar(sql).fetch_one(db).await
}

/// The path of a one-time link for choosing a password. Without a user, it sets up the first administrator.
pub async fn invite(db: &PgPool, user: Option<i64>) -> Result<String> {
    let token = random_text();
    sqlx::query("DELETE FROM invites WHERE expires_at < now() OR user_id IS NOT DISTINCT FROM $1")
        .bind(user)
        .execute(db)
        .await?;
    sqlx::query("INSERT INTO invites (hash, user_id, expires_at) VALUES ($1, $2, now() + interval '7 days')")
        .bind(hash(&token))
        .bind(user)
        .execute(db)
        .await?;
    // After the # so that it never reaches a server log.
    Ok(format!("/{}#{token}", if user.is_some() { "join" } else { "setup" }))
}

/// Uses an invitation. The email only matters for the first administrator.
pub async fn accept(db: &PgPool, token: &str, email: &str, password: &str) -> Result<i64> {
    let password = scramble(password)?;
    let mut tx = db.begin().await?;
    let sql = "DELETE FROM invites WHERE hash = $1 AND expires_at > now() RETURNING user_id";
    let invited: Option<Option<i64>> = sqlx::query_scalar(sql).bind(hash(token)).fetch_optional(&mut *tx).await?;
    let user = match invited.context("this link has expired or was already used")? {
        Some(user) => user,
        None => {
            let user = add(&mut *tx, email).await?;
            sqlx::query("UPDATE users SET role = 'admin' WHERE id = $1").bind(user).execute(&mut *tx).await?;
            user
        }
    };
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1").bind(user).bind(password).execute(&mut *tx).await?;
    // A new password signs out everywhere else.
    sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(user).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(user)
}

pub async fn set_password(db: &PgPool, user: i64, password: &str) -> Result<()> {
    let password = scramble(password)?;
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1").bind(user).bind(password).execute(db).await?;
    Ok(())
}

fn scramble(password: &str) -> Result<String> {
    if password.chars().count() < 10 {
        bail!("use at least 10 characters for the password");
    }
    let salt = SaltString::generate(&mut OsRng);
    let hash = block_in_place(|| Argon2::default().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()));
    Ok(hash?)
}

/// The person with this email and password.
pub async fn check_password(db: &PgPool, email: &str, password: &str) -> Result<Option<i64>> {
    let sql = "SELECT id, password_hash FROM users
               WHERE email = lower(trim($1)) AND disabled_at IS NULL AND password_hash IS NOT NULL";
    let found: Option<(i64, String)> = sqlx::query_as(sql).bind(email).fetch_optional(db).await?;
    // Takes as long for an unknown email, so nobody can find out who has an account.
    const NOBODY: &str = "$argon2id$v=19$m=19456,t=2,p=1$bWV0ZXJob3VzZXNhbHQ$XqQmUbdHjBvhCvYyPp0xkCWvXJ8pUOJpWXpjvW0c9hE";
    let saved = found.as_ref().map_or(NOBODY, |(_, hash)| hash);
    let saved = PasswordHash::new(saved)?;
    let matches = block_in_place(|| Argon2::default().verify_password(password.as_bytes(), &saved).is_ok());
    Ok(found.map(|(id, _)| id).filter(|_| matches))
}

pub async fn start_session(db: &PgPool, user: i64) -> Result<String> {
    let token = random_text();
    sqlx::query("DELETE FROM sessions WHERE expires_at < now()").execute(db).await?;
    sqlx::query("INSERT INTO sessions (hash, user_id, expires_at) VALUES ($1, $2, now() + interval '30 days')")
        .bind(hash(&token))
        .bind(user)
        .execute(db)
        .await?;
    Ok(token)
}

pub async fn session(db: &PgPool, token: &str) -> sqlx::Result<Option<Me>> {
    let sql = "SELECT u.id, u.email, u.role, u.team_id, t.name AS team
               FROM sessions s JOIN users u ON u.id = s.user_id LEFT JOIN teams t ON t.id = u.team_id
               WHERE s.hash = $1 AND s.expires_at > now() AND u.disabled_at IS NULL";
    sqlx::query_as(sql).bind(hash(token)).fetch_optional(db).await
}

/// The person whose key this is, if it may manage Meterhouse.
pub async fn with_key(db: &PgPool, key: &str) -> sqlx::Result<Option<Me>> {
    let sql = "SELECT u.id, u.email, u.role, u.team_id, t.name AS team
               FROM api_keys k JOIN users u ON u.id = k.user_id LEFT JOIN teams t ON t.id = u.team_id
               WHERE k.hash = $1 AND k.manages AND k.revoked_at IS NULL AND (k.expires_at IS NULL OR k.expires_at > now()) AND u.disabled_at IS NULL";
    sqlx::query_as(sql).bind(hash(key)).fetch_optional(db).await
}

pub async fn preferences(db: &PgPool, user: i64) -> sqlx::Result<Value> {
    sqlx::query_scalar("SELECT preferences FROM users WHERE id = $1").bind(user).fetch_one(db).await
}

pub async fn set_preferences(db: &PgPool, user: i64, preferences: &Value) -> Result<()> {
    if !preferences.is_object() || preferences.to_string().len() > 200_000 {
        bail!("these settings cannot be saved");
    }
    sqlx::query("UPDATE users SET preferences = $2 WHERE id = $1").bind(user).bind(preferences).execute(db).await?;
    Ok(())
}

pub async fn end_session(db: &PgPool, token: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM sessions WHERE hash = $1").bind(hash(token)).execute(db).await.map(|_| ())
}
