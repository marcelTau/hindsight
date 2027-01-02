//! Verified, offline copies of an explicitly selected household journal.
use crate::owner_enrollment::prepared_options;
use sqlx::{
    ConnectOptions, Connection, SqliteConnection,
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};

pub async fn snapshot(
    directory: &Path,
    instance: &str,
    destination: &Path,
) -> Result<(), &'static str> {
    let options = prepared_options(directory, instance)?;
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let parent = destination
        .parent()
        .ok_or("Use an absolute path to a new destination directory")?;
    if !destination.is_absolute()
        || destination
            .file_name()
            .is_none_or(|name| parent.join(name).as_os_str() != destination.as_os_str())
        || parent.canonicalize().ok().as_deref().map(Path::as_os_str) != Some(parent.as_os_str())
        || parent.starts_with(checkout)
        || parent.ancestors().any(|ancestor| {
            let git = ancestor.join(".git");
            git.is_file() || git.join("HEAD").is_file()
        })
    {
        return Err("Use a new directory under a canonical parent outside the checkout");
    }
    if [
        "journal.sqlite-wal",
        "journal.sqlite-shm",
        "journal.sqlite-journal",
    ]
    .iter()
    .any(|name| directory.join(name) == destination)
    {
        return Err("The destination cannot occupy a journal sidecar path");
    }
    let path = destination.join("journal.sqlite");
    let filename = path.to_str().ok_or("Use a UTF-8 destination path")?;
    let mut source = options
        .read_only(true)
        .pragma("temp_store", "MEMORY")
        .connect()
        .await
        .map_err(|_| "Cannot open prepared journal")?;
    if !matches_household(&mut source, instance)
        .await
        .map_err(|_| "Cannot verify prepared journal")?
    {
        return Err("Prepared journal does not match an enrolled schema 9 household");
    }

    fs::DirBuilder::new()
        .mode(0o700)
        .create(destination)
        .map_err(|_| "Cannot create new destination directory")?;
    write_backup(&mut source, instance, destination, &path, filename)
        .await
        .map_err(|_| "Cannot verify household backup. Use a new destination for another attempt")
}

async fn matches_household(db: &mut SqliteConnection, instance: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT (SELECT user_version FROM pragma_user_version) = 9
            AND EXISTS (
                SELECT 1 FROM main.household_instance AS instance
                JOIN main.accounts AS owner ON owner.id = instance.owner_id
                WHERE instance.singleton = 1 AND instance.instance_id = ?
                  AND owner.role = 'owner' AND owner.state = 'active'
                  AND owner.credential_revision > 0 AND owner.password_verifier IS NOT NULL
            )",
    )
    .bind(instance)
    .fetch_one(db)
    .await
}

async fn write_backup(
    source: &mut SqliteConnection,
    instance: &str,
    destination: &Path,
    path: &Path,
    filename: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    // SQLite accepts an empty output file. Create it ourselves with private
    // permissions before any journal pages are written.
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    sqlx::query("VACUUM main INTO ?")
        .bind(filename)
        .execute(source)
        .await?;

    let mut copy = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Delete)
        .pragma("trusted_schema", "OFF")
        .pragma("secure_delete", "ON")
        .pragma("temp_store", "MEMORY")
        .connect()
        .await?;
    let mut tx = copy.begin().await?;
    if !matches_household(&mut tx, instance).await? {
        return Err("copied household did not match the expected instance".into());
    }
    let checks: Vec<String> = sqlx::query_scalar("PRAGMA main.integrity_check")
        .fetch_all(&mut *tx)
        .await?;
    if checks != ["ok"]
        || sqlx::query("PRAGMA main.foreign_key_check")
            .fetch_optional(&mut *tx)
            .await?
            .is_some()
    {
        return Err("copied household failed verification".into());
    }
    sqlx::query("DELETE FROM main.account_actions")
        .execute(&mut *tx)
        .await?;
    let has_devices: bool = sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM main.sqlite_schema WHERE type = 'table' AND name = 'import_devices'
        )",
    )
    .fetch_one(&mut *tx)
    .await?;
    if has_devices {
        sqlx::query(
            "UPDATE main.import_devices SET token_digest = NULL WHERE token_digest IS NOT NULL",
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    copy.close().await?;
    file.sync_all()?;

    let marker = destination.join("instance-id");
    let temporary_marker = destination.join(".instance-id.tmp");
    let mut identity = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary_marker)?;
    writeln!(identity, "{instance}")?;
    identity.sync_all()?;
    let directory = File::open(destination)?;
    File::open(destination.parent().unwrap())?.sync_all()?;
    fs::rename(&temporary_marker, &marker)?;
    if let Err(error) = directory.sync_all() {
        let _ = fs::remove_file(&marker);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{account_lifecycle, owner_adoption};
    use sqlx::sqlite::SqlitePoolOptions;

    #[tokio::test]
    async fn recovery_preserves_journals_and_passwords_and_revokes_tokens() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy_path = tmp.path().join("legacy.sqlite");
        let legacy = hindsight::open(&legacy_path).await.unwrap();
        sqlx::query("INSERT INTO days(day, note) VALUES ('2031-04-08', 'Folded a paper bird')")
            .execute(&legacy)
            .await
            .unwrap();
        legacy.close().await;
        let directory = tmp.path().join("household");
        let instance = owner_adoption::prepare(&legacy_path, &directory, "owner")
            .await
            .unwrap();
        let source = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                prepared_options(&directory, &instance)
                    .unwrap()
                    .journal_mode(SqliteJournalMode::Wal),
            )
            .await
            .unwrap();
        let destination = tmp.path().join("recovered");
        assert!(snapshot(&directory, &instance, &destination).await.is_err());
        assert!(!destination.exists());

        sqlx::query(
            "UPDATE accounts SET state = 'active', password_verifier = 'owner-verifier',
                 credential_revision = 1 WHERE role = 'owner'",
        )
        .execute(&source)
        .await
        .unwrap();
        account_lifecycle::operate(
            &directory,
            &instance,
            "member",
            account_lifecycle::Operation::Invite,
        )
        .await
        .unwrap();
        let member_id: i64 = sqlx::query_scalar(
            "UPDATE accounts SET state = 'active', password_verifier = 'member-verifier',
                 credential_revision = 1 WHERE login = 'member' RETURNING id",
        )
        .fetch_one(&source)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO days(account_id, day, note) VALUES (?, '2031-04-08', 'Painted a kite')",
        )
        .bind(member_id)
        .execute(&source)
        .await
        .unwrap();
        snapshot(&directory, &instance, &tmp.path().join("before-devices"))
            .await
            .unwrap();

        hindsight::imports::initialize_devices(&source)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO import_devices(account_id, device, token_digest, profile, revision)
             VALUES (?, 'fictional-phone', randomblob(32), '{}', 1)",
        )
        .bind(member_id)
        .execute(&source)
        .await
        .unwrap();
        snapshot(&directory, &instance, &destination).await.unwrap();
        assert!(snapshot(&directory, &instance, &destination).await.is_err());
        assert!(!destination.join("journal.sqlite-wal").exists());
        assert!(!destination.join("journal.sqlite-shm").exists());
        assert!(!destination.join("journal.sqlite-journal").exists());

        let mut copy = prepared_options(&destination, &instance)
            .unwrap()
            .read_only(true)
            .connect()
            .await
            .unwrap();
        let journals: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT a.login, a.password_verifier, d.note FROM days AS d
             JOIN accounts AS a ON a.id = d.account_id ORDER BY a.login",
        )
        .fetch_all(&mut copy)
        .await
        .unwrap();
        assert_eq!(
            journals,
            [
                (
                    "member".into(),
                    "member-verifier".into(),
                    "Painted a kite".into()
                ),
                (
                    "owner".into(),
                    "owner-verifier".into(),
                    "Folded a paper bird".into()
                )
            ]
        );
        let revocations = "SELECT (SELECT count(*) FROM account_actions),
            (SELECT count(*) FROM import_devices WHERE token_digest IS NOT NULL)";
        let copied: (i64, i64) = sqlx::query_as(revocations)
            .fetch_one(&mut copy)
            .await
            .unwrap();
        let original: (i64, i64) = sqlx::query_as(revocations)
            .fetch_one(&source)
            .await
            .unwrap();
        assert_eq!(copied, (0, 0));
        assert_eq!(original, (1, 1));
    }
}
