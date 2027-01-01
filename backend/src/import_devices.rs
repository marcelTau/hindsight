//! Device credentials for the isolated household receiver.
use super::{Profile, Source, Status, bearer, body, decode, readings, storage_status, valid_token};
use crate::{
    journal_access::{Scope, digest},
    measurements::import_scoped,
};
use axum::{
    Router,
    extract::{Request, State},
    routing::post,
};
use sqlx::{SqliteConnection, SqlitePool};

const PHONE: &str = "health-auto-export";

const CREATE_DEVICES: &str = "
CREATE TABLE IF NOT EXISTS import_devices (
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    device TEXT NOT NULL,
    token_digest BLOB UNIQUE CHECK(token_digest IS NULL OR length(token_digest) = 32),
    profile TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    last_received_at INTEGER,
    PRIMARY KEY (account_id, device)
) STRICT;
CREATE TRIGGER IF NOT EXISTS revoke_disabled_import_devices
AFTER UPDATE OF state ON accounts
WHEN NEW.state = 'disabled' AND OLD.state != 'disabled'
BEGIN
    UPDATE import_devices SET token_digest = NULL, revision = revision + 1
    WHERE account_id = NEW.id AND token_digest IS NOT NULL;
END;";

pub async fn initialize_devices(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::raw_sql(CREATE_DEVICES).execute(&mut *tx).await?;
    tx.commit().await
}

async fn issue(
    db: &mut SqliteConnection,
    account_id: i64,
    device: &str,
    profile: &Profile,
    token: &str,
) -> Result<(), sqlx::Error> {
    let profile =
        serde_json::to_string(profile).map_err(|err| sqlx::Error::Protocol(err.to_string()))?;
    sqlx::query(
        "INSERT INTO import_devices(account_id, device, token_digest, profile, revision)
         VALUES (?, ?, ?, ?, 1)
         ON CONFLICT(account_id, device) DO UPDATE SET
            token_digest = excluded.token_digest, profile = excluded.profile,
            revision = import_devices.revision + 1, last_received_at = NULL",
    )
    .bind(account_id)
    .bind(device)
    .bind(digest(token))
    .bind(profile)
    .execute(db)
    .await?;
    Ok(())
}

fn name_valid(device: &str) -> bool {
    !device.is_empty()
        && device.len() <= 64
        && device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

async fn provision(
    pool: &SqlitePool,
    login: &str,
    device: &str,
    profile: &std::path::Path,
    token: &str,
    owner_only: bool,
) -> Result<(), &'static str> {
    use std::{fs, os::unix::fs::PermissionsExt};
    if !name_valid(device) || !valid_token(token) {
        return Err("Invalid device name or credential");
    }
    let checkout = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    if profile.canonicalize().ok().as_deref() != Some(profile)
        || profile.starts_with(checkout)
        || !fs::symlink_metadata(profile).is_ok_and(|meta| {
            meta.is_file()
                && meta.len() <= super::PROFILE_LIMIT as u64
                && meta.permissions().mode() & 0o077 == 0
        })
    {
        return Err("Use an absolute path to a private profile file outside the checkout");
    }
    let profile: Profile =
        serde_json::from_slice(&fs::read(profile).map_err(|_| "Cannot read profile")?)
            .ok()
            .filter(|p: &Profile| p.token.is_none() && p.valid())
            .ok_or("Invalid device profile")?;
    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|_| "Cannot open device transaction")?;
    let account: i64 = sqlx::query_scalar(
        "SELECT id FROM accounts WHERE login = ? AND state = 'active' AND (? = 0 OR role = 'owner')",
    ).bind(login).bind(owner_only).fetch_optional(&mut *tx).await
        .map_err(|_| "Cannot check device account")?.ok_or("Device requires an eligible active account")?;
    sqlx::raw_sql(CREATE_DEVICES)
        .execute(&mut *tx)
        .await
        .map_err(|_| "Cannot initialize device storage")?;
    issue(&mut tx, account, device, &profile, token)
        .await
        .map_err(|_| "Cannot save device")?;
    tx.commit().await.map_err(|_| "Cannot commit device")
}

pub async fn provision_device(
    pool: &SqlitePool,
    login: &str,
    device: &str,
    profile: &std::path::Path,
    token: &str,
) -> Result<(), &'static str> {
    provision(pool, login, device, profile, token, false).await
}

pub async fn adopt_device(
    pool: &SqlitePool,
    login: &str,
    device: &str,
    profile: &std::path::Path,
    token: &str,
) -> Result<(), &'static str> {
    provision(pool, login, device, profile, token, true).await
}

pub async fn revoke_device(
    pool: &SqlitePool,
    login: &str,
    device: &str,
) -> Result<(), &'static str> {
    let updated = sqlx::query(
        "UPDATE import_devices SET token_digest = NULL, revision = revision + 1
         WHERE device = ? AND token_digest IS NOT NULL
           AND account_id = (SELECT id FROM accounts WHERE login = ?)",
    )
    .bind(device)
    .bind(login)
    .execute(pool)
    .await
    .map_err(|_| "Cannot revoke device")?;
    if updated.rows_affected() != 1 {
        return Err("No active device for this account");
    }
    Ok(())
}

pub(crate) async fn provision_phone(
    db: &mut SqliteConnection,
    account_id: i64,
    token: &str,
) -> Result<(), sqlx::Error> {
    let source = || {
        Some(Source {
            name: "Apple Health".to_owned(),
            alias: "apple-health".to_owned(),
            allow_missing: true,
            allow_any_source: true,
        })
    };
    let profile = Profile {
        token: None,
        steps: source(),
        energy: source(),
        protein: source(),
        caffeine: source(),
        daily_weight: source(),
        weight: None,
    };
    issue(db, account_id, PHONE, &profile, token).await
}

pub(crate) async fn disconnect_phone(
    db: &mut SqliteConnection,
    account_id: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE import_devices SET token_digest = NULL, revision = revision + 1
         WHERE account_id = ? AND device = ? AND token_digest IS NOT NULL",
    )
    .bind(account_id)
    .bind(PHONE)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn phone_status(
    db: &mut SqliteConnection,
    account_id: i64,
) -> Result<(bool, Option<i64>), sqlx::Error> {
    Ok(sqlx::query_as(
        "SELECT token_digest IS NOT NULL, last_received_at FROM import_devices
         WHERE account_id = ? AND device = ?",
    )
    .bind(account_id)
    .bind(PHONE)
    .fetch_optional(db)
    .await?
    .unwrap_or_default())
}

pub fn household_router(pool: SqlitePool) -> Router {
    Router::new()
        .route("/imports/v1/health", post(receive))
        .with_state(pool)
}

async fn receive(State(pool): State<SqlitePool>, req: Request) -> Result<Status, Status> {
    let token = bearer(req.headers())?;
    if !valid_token(token) {
        return Err(Status::UNAUTHORIZED);
    }
    let token_digest = digest(token);
    let (account, device, revision, profile): (i64, String, i64, String) = sqlx::query_as(
        "SELECT d.account_id, d.device, d.revision, d.profile FROM import_devices AS d
         JOIN accounts AS a ON a.id = d.account_id
         WHERE d.token_digest = ? AND a.state = 'active'",
    )
    .bind(&token_digest)
    .fetch_optional(&pool)
    .await
    .map_err(|_| Status::SERVICE_UNAVAILABLE)?
    .ok_or(Status::UNAUTHORIZED)?;
    let profile: Profile = serde_json::from_str(&profile)
        .ok()
        .filter(|p: &Profile| p.token.is_none() && p.valid())
        .ok_or(Status::SERVICE_UNAVAILABLE)?;
    let bytes = body(req).await?;
    let export = decode(&bytes, &profile)?;
    let readings = readings(&profile, &export, false)?;
    let samples: Vec<_> = readings.iter().map(super::Reading::sample).collect();

    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|_| Status::SERVICE_UNAVAILABLE)?;
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM import_devices AS d
         JOIN accounts AS a ON a.id = d.account_id
         WHERE d.account_id = ? AND d.device = ? AND d.revision = ?
          AND d.token_digest = ? AND a.state = 'active')",
    )
    .bind(account)
    .bind(&device)
    .bind(revision)
    .bind(&token_digest)
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| Status::SERVICE_UNAVAILABLE)?;
    if !active {
        return Err(Status::UNAUTHORIZED);
    }
    if !samples.is_empty() {
        import_scoped(&mut tx, Scope::Household(account), &samples)
            .await
            .map_err(storage_status)?;
        sqlx::query(
            "UPDATE import_devices SET last_received_at = unixepoch()
             WHERE account_id = ? AND device = ?",
        )
        .bind(account)
        .bind(&device)
        .execute(&mut *tx)
        .await
        .map_err(|_| Status::SERVICE_UNAVAILABLE)?;
    }
    tx.commit().await.map_err(|_| Status::SERVICE_UNAVAILABLE)?;
    Ok(Status::NO_CONTENT)
}
