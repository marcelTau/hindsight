//! One-time owner enrollment on an explicitly selected, prepared journal.
use argon2::{Algorithm, Argon2, Params, Version, password_hash::PasswordHasher};
use sqlx::{ConnectOptions, Connection, sqlite::SqliteConnectOptions};
use std::{
    fs,
    io::{self, IsTerminal, Read},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};
use zeroize::Zeroizing;

const MAX_PASSWORD_BYTES: usize = 1024;
const MAX_INPUT_BYTES: u64 = (2 * MAX_PASSWORD_BYTES + 2) as u64;

const PENDING_OWNER: &str = "role = 'owner' AND state = 'pending'
    AND credential_revision = 0 AND password_verifier IS NULL
    AND id IN (SELECT owner_id FROM household_instance WHERE singleton = 1 AND instance_id = ?)
    AND (SELECT user_version FROM pragma_user_version) = 8";

pub(crate) fn prepared_options(
    directory: &Path,
    expected_instance: &str,
) -> Result<SqliteConnectOptions, &'static str> {
    if expected_instance.len() != 32
        || !expected_instance
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("Invalid instance ID");
    }
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    if directory.canonicalize().ok().as_deref() != Some(directory)
        || directory.starts_with(checkout)
        || !fs::symlink_metadata(directory)
            .is_ok_and(|meta| meta.is_dir() && meta.permissions().mode() & 0o077 == 0)
    {
        return Err("Use the absolute path to a private prepared directory outside the checkout");
    }
    let marker = directory.join("instance-id");
    let journal = directory.join("journal.sqlite");
    if !private_file(&marker)
        || !private_file(&journal)
        || fs::metadata(&marker).map(|meta| meta.len()).ok() != Some(33)
        || fs::read_to_string(&marker).ok().as_deref() != Some(&format!("{expected_instance}\n"))
    {
        return Err("Prepared journal does not match the expected instance");
    }

    Ok(SqliteConnectOptions::new()
        .filename(journal)
        .create_if_missing(false)
        .foreign_keys(true)
        .pragma("trusted_schema", "OFF"))
}

pub async fn enroll(directory: &Path, expected_instance: &str) -> Result<(), &'static str> {
    let mut connection = prepared_options(directory, expected_instance)?
        .connect()
        .await
        .map_err(|_| "Cannot open prepared journal")?;
    let pending: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM accounts WHERE {PENDING_OWNER})"
    ))
    .bind(expected_instance)
    .fetch_one(&mut connection)
    .await
    .map_err(|_| "Cannot verify the prepared journal")?;
    if !pending {
        return Err("No pending owner for this prepared instance");
    }

    let password_verifier = read_verifier()?;
    // Recheck after reading and hashing the password. If a second enrollment
    // wins first, this statement cannot replace its credentials.
    let mut transaction = connection
        .begin()
        .await
        .map_err(|_| "Cannot begin owner enrollment")?;
    let updated = sqlx::query(&format!(
        "UPDATE accounts SET password_verifier = ?, state = 'active',
         credential_revision = credential_revision + 1 WHERE {PENDING_OWNER}"
    ))
    .bind(password_verifier)
    .bind(expected_instance)
    .execute(&mut *transaction)
    .await
    .map_err(|_| "Cannot save owner enrollment")?;
    if updated.rows_affected() != 1 {
        return Err("Owner enrollment is no longer pending for this instance");
    }
    transaction
        .commit()
        .await
        .map_err(|_| "Cannot commit owner enrollment")
}

fn private_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_file() && meta.nlink() == 1 && meta.permissions().mode() & 0o077 == 0
    })
}

fn read_verifier() -> Result<String, &'static str> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Err("Pipe two matching password lines from a hidden prompt on standard input");
    }
    let mut input = Zeroizing::new(Vec::with_capacity(MAX_INPUT_BYTES as usize + 1));
    stdin
        .lock()
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut input)
        .map_err(|_| "Cannot read password input")?;
    if input.len() as u64 > MAX_INPUT_BYTES {
        return Err("Password input is too long");
    }
    let text = std::str::from_utf8(&input).map_err(|_| "Use a UTF-8 password")?;
    let text = text.strip_suffix('\n').unwrap_or(text);
    let (password, confirmation) = text
        .split_once('\n')
        .ok_or("Provide the password and its confirmation on two lines")?;
    if confirmation.contains('\n') || password != confirmation {
        return Err("Passwords do not match");
    }
    if !valid_new_password(password) {
        return Err(
            "Use at least 15 characters, at most 1024 UTF-8 bytes, and no control characters",
        );
    }
    make_verifier(password.as_bytes())
}

pub(crate) fn valid_new_password(password: &str) -> bool {
    password.len() <= MAX_PASSWORD_BYTES
        && password.chars().count() >= 15
        && !password.chars().any(char::is_control)
}

pub(crate) fn make_verifier(password: &[u8]) -> Result<String, &'static str> {
    // OWASP's baseline Argon2id parameters. The verifier includes the
    // algorithm, version, parameters and randomly generated salt.
    let params =
        Params::new(19 * 1024, 2, 1, None).map_err(|_| "Cannot set password parameters")?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(password)
        .map(|verifier| verifier.to_string())
        .map_err(|_| "Cannot create password verifier")
}
