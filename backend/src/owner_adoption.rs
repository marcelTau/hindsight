//! Explicit offline preparation of a verified schema 7 snapshot.
use sqlx::{ConnectOptions, SqliteConnection, sqlite::SqliteConnectOptions};
use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};
use tokio_rustls::rustls::crypto::ring;

const LEGACY_VERSION: i64 = 7;
const OWNER_ID: i64 = 1;
const ADOPT: &str = include_str!("../migrations/008_adopt_owner.sql");
const OWNED: &[(&str, &str)] = &[
    ("days", "day, note, happiness, scale"),
    ("habits", "id, name, start_day, end_day"),
    ("habit_outcomes", "habit_id, day, outcome"),
    ("tags", "key, name"),
    ("day_tags", "day, tag"),
    ("questions", "id, wording, archived"),
    ("question_wordings", "question, wording"),
    ("reflections", "day, question, wording, answer"),
    (
        "measurements",
        "id, day, metric, amount, unit, source, observed_at, received_at, state",
    ),
    ("events", "id, kind, label, start_day, end_day"),
    ("steps", "day, total, unit, source, observed_at"),
];

pub async fn prepare(
    source: &Path,
    destination: &Path,
    owner: &str,
) -> Result<String, &'static str> {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let source = source
        .canonicalize()
        .ok()
        .filter(|canonical| canonical == source && !canonical.starts_with(checkout))
        .ok_or("Use an absolute, canonical snapshot path outside the checkout")?;
    let parent = destination
        .parent()
        .ok_or("Use an absolute path to a new destination directory")?;
    if !destination.is_absolute()
        || destination
            .file_name()
            .is_none_or(|name| parent.join(name) != destination)
        || parent.canonicalize().ok().as_deref() != Some(parent)
        || parent.starts_with(checkout)
    {
        return Err("Use a new directory under a canonical parent outside the checkout");
    }
    validate_snapshot_path(&source, destination)?;
    let login = canonical_login(owner).ok_or(
        "Use an owner login of 1 to 64 ASCII letters, digits, dots, underscores or hyphens, starting with a letter or digit",
    )?;
    let instance = random_id()?;
    let account_key = random_id()?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(destination)
        .map_err(|_| "Cannot create new destination directory")?;
    prepare_copy(&source, destination, &login, &instance, &account_key)
        .await
        .map_err(|_| "Cannot verify prepared journal. Use a new destination for another attempt")?;
    Ok(instance)
}

pub(crate) fn canonical_login(value: &str) -> Option<String> {
    (value.len() <= 64
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
    .then(|| value.to_ascii_lowercase())
}

fn validate_snapshot_path(path: &Path, destination: &Path) -> Result<(), &'static str> {
    if !path.is_file() {
        return Err("Use a verified standalone snapshot file");
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        if Path::new(&sidecar) == destination {
            return Err("The destination cannot occupy a snapshot sidecar path");
        }
        match fs::symlink_metadata(&sidecar) {
            Ok(_) => return Err("Use a verified standalone snapshot with no SQLite sidecar files"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err("Cannot inspect snapshot"),
        }
    }
    Ok(())
}

fn random_id() -> Result<String, &'static str> {
    let mut bytes = [0; 16];
    ring::default_provider()
        .secure_random
        .fill(&mut bytes)
        .map_err(|_| "Cannot generate household identifier")?;
    let mut id = String::with_capacity(32);
    for byte in bytes {
        write!(id, "{byte:02x}").unwrap();
    }
    Ok(id)
}

// SQLite URI parameters make the reference read-only even on a writable
// connection. Encode the path bytes so that filenames cannot add parameters.
fn snapshot_uri(path: &Path) -> String {
    let mut uri = String::from("file:");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            write!(uri, "%{byte:02X}").unwrap();
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    uri
}

async fn prepare_copy(
    source: &Path,
    destination: &Path,
    login: &str,
    instance: &str,
    account_key: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    use sqlx::Connection;

    let path = destination.join("journal.sqlite");
    let mut copy = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    io::copy(&mut File::open(source)?, &mut copy)?;
    copy.sync_all()?;
    drop(copy);

    let mut db = SqliteConnectOptions::new()
        .filename(&path)
        .foreign_keys(true)
        .pragma("trusted_schema", "OFF")
        .connect()
        .await?;
    sqlx::query("ATTACH DATABASE ? AS legacy")
        .bind(snapshot_uri(source))
        .execute(&mut db)
        .await?;
    let mut transaction = db.begin().await?;
    if sqlx::query_scalar::<_, i64>("PRAGMA legacy.user_version")
        .fetch_one(&mut *transaction)
        .await?
        != LEGACY_VERSION
    {
        return Err("unsupported source schema".into());
    }
    let entities: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, type FROM legacy.sqlite_schema
         WHERE type IN ('table', 'view', 'trigger') AND name NOT GLOB 'sqlite_*'
         ORDER BY name",
    )
    .fetch_all(&mut *transaction)
    .await?;
    let mut expected: Vec<_> = OWNED
        .iter()
        .map(|&(name, _)| (name, if name == "steps" { "view" } else { "table" }))
        .collect();
    expected.push(("rating_scales", "table"));
    let has_order = entities
        .iter()
        .any(|(name, kind)| name == "habit_order" && kind == "table");
    if has_order {
        expected.push(("habit_order", "table"));
    }
    expected.sort_unstable();
    if !entities
        .iter()
        .map(|(name, kind)| (name.as_str(), kind.as_str()))
        .eq(expected)
    {
        return Err("unexpected snapshot schema objects".into());
    }
    for &(table, expected) in OWNED
        .iter()
        .chain(&[("rating_scales", "id, minimum, maximum")])
        .chain(has_order.then_some(&("habit_order", "habit_id, position")))
    {
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_xinfo(?, 'legacy') ORDER BY cid")
                .bind(table)
                .fetch_all(&mut *transaction)
                .await?;
        if !columns.iter().map(String::as_str).eq(expected.split(", ")) {
            return Err("unexpected snapshot columns".into());
        }
    }
    check_database(&mut transaction, "legacy").await?;
    let contains_entries: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM legacy.days)
             OR EXISTS(SELECT 1 FROM legacy.habits)
             OR EXISTS(SELECT 1 FROM legacy.tags)
             OR EXISTS(SELECT 1 FROM legacy.reflections)
             OR EXISTS(SELECT 1 FROM legacy.measurements)
             OR EXISTS(SELECT 1 FROM legacy.events)
             OR EXISTS(SELECT 1 FROM legacy.questions WHERE id NOT IN (1, 2) OR archived != 0)
             OR EXISTS(SELECT 1 FROM legacy.question_wordings WHERE
                        (question = 1 AND wording != 'What surprised you?')
                        OR (question = 2 AND wording != 'What would you try again?'))",
    )
    .fetch_one(&mut *transaction)
    .await?;
    if !contains_entries {
        return Err("snapshot contains no journal data to adopt".into());
    }
    sqlx::raw_sql(
        "CREATE TABLE accounts (
             id INTEGER PRIMARY KEY,
             login TEXT NOT NULL UNIQUE,
             account_key TEXT NOT NULL UNIQUE,
             role TEXT NOT NULL CHECK(role IN ('owner', 'member')),
             state TEXT NOT NULL CHECK(state IN ('pending', 'active', 'disabled')),
             password_verifier TEXT,
             credential_revision INTEGER NOT NULL DEFAULT 0 CHECK(credential_revision >= 0),
             created_at INTEGER NOT NULL DEFAULT (unixepoch()),
             CHECK(state != 'active' OR password_verifier IS NOT NULL)
         ) STRICT;
         CREATE TEMP TABLE owner_adoption_target(account_id INTEGER NOT NULL) STRICT;",
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query("INSERT INTO accounts(id, login, account_key, role, state) VALUES (?, ?, ?, 'owner', 'pending')")
        .bind(OWNER_ID)
        .bind(login)
        .bind(account_key)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("INSERT INTO temp.owner_adoption_target VALUES (?)")
        .bind(OWNER_ID)
        .execute(&mut *transaction)
        .await?;
    sqlx::raw_sql(ADOPT).execute(&mut *transaction).await?;
    if has_order {
        sqlx::query(include_str!("../migrations/009_habit_order.sql"))
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "INSERT INTO main.habit_order SELECT habit_id, position FROM legacy.habit_order",
        )
        .execute(&mut *transaction)
        .await?;
        if !equal_rows(
            &mut transaction,
            "SELECT habit_id, position FROM main.habit_order",
            "SELECT habit_id, position FROM legacy.habit_order",
        )
        .await?
        {
            return Err("habit order parity check failed".into());
        }
    }
    for &(table, columns) in OWNED {
        let adopted = format!("SELECT {columns} FROM main.{table} WHERE account_id = {OWNER_ID}");
        let legacy = format!("SELECT {columns} FROM legacy.{table}");
        if !equal_rows(&mut transaction, &adopted, &legacy).await?
            || sqlx::query_scalar::<_, bool>(&format!(
                "SELECT EXISTS(SELECT 1 FROM main.{table} WHERE account_id != {OWNER_ID})"
            ))
            .fetch_one(&mut *transaction)
            .await?
        {
            return Err("legacy ownership or row parity check failed".into());
        }
    }
    for (adopted, legacy) in [
        (
            "SELECT id, minimum, maximum FROM main.rating_scales",
            "SELECT id, minimum, maximum FROM legacy.rating_scales",
        ),
        (
            "SELECT max(coalesce((SELECT max(seq) FROM main.sqlite_sequence WHERE name = 'events'), 0),
                        coalesce((SELECT max(id) FROM main.events), 0))",
            "SELECT max(coalesce((SELECT max(seq) FROM legacy.sqlite_sequence WHERE name = 'events'), 0),
                        coalesce((SELECT max(id) FROM legacy.events), 0))",
        ),
    ] {
        if !equal_rows(&mut transaction, adopted, legacy).await? {
            return Err("legacy reference or sequence check failed".into());
        }
    }
    check_database(&mut transaction, "main").await?;
    sqlx::raw_sql(
        "DROP TABLE temp.owner_adoption_target;
         CREATE TABLE household_instance (
             singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
             instance_id TEXT NOT NULL UNIQUE,
             owner_id INTEGER NOT NULL REFERENCES accounts(id)
         ) STRICT;",
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query("INSERT INTO household_instance VALUES (1, ?, ?)")
        .bind(instance)
        .bind(OWNER_ID)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("PRAGMA main.user_version = 8")
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    db.close().await?;

    let temporary_marker = destination.join(".instance-id.tmp");
    let mut identity = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary_marker)?;
    writeln!(identity, "{instance}")?;
    identity.sync_all()?;
    fs::rename(&temporary_marker, destination.join("instance-id"))?;
    File::open(destination)?.sync_all()?;
    File::open(destination.parent().unwrap())?.sync_all()?;
    Ok(())
}

async fn equal_rows(
    db: &mut SqliteConnection,
    left: &str,
    right: &str,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(&format!(
        "SELECT (SELECT count(*) FROM ({left})) = (SELECT count(*) FROM ({right}))
             AND NOT EXISTS ({left} EXCEPT {right})
             AND NOT EXISTS ({right} EXCEPT {left})"
    ))
    .fetch_one(db)
    .await
}

async fn check_database(
    db: &mut SqliteConnection,
    schema: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let integrity: Vec<String> = sqlx::query_scalar(&format!("PRAGMA {schema}.integrity_check"))
        .fetch_all(&mut *db)
        .await?;
    let broken_fk = sqlx::query(&format!("PRAGMA {schema}.foreign_key_check"))
        .fetch_optional(db)
        .await?
        .is_some();
    if integrity != ["ok"] || broken_fk {
        return Err("snapshot or prepared database failed verification".into());
    }
    Ok(())
}
