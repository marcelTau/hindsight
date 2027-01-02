use sqlx::{ConnectOptions, sqlite::SqliteConnectOptions};
use std::{
    fs,
    io::{ErrorKind, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::{Child, Command, Output, Stdio},
};

const ADOPT_OWNER: &str = include_str!("../migrations/008_adopt_owner.sql");

fn prepare(snapshot: &Path, destination: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hindsight"))
        .arg("--prepare-owner-journal")
        .arg(snapshot)
        .arg(destination)
        .arg("Sample.Owner")
        .output()
        .unwrap()
}

fn enroll(directory: &Path, instance: &str, input: &[u8]) -> Child {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hindsight"))
        .arg("--enroll-owner-journal")
        .arg(directory)
        .arg(instance)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Err(error) = child.stdin.take().unwrap().write_all(input) {
        assert_eq!(error.kind(), ErrorKind::BrokenPipe);
    }
    child
}

#[tokio::test]
async fn enrollment_checks_the_prepared_instance_and_saves_one_salted_verifier() {
    use argon2::{
        Argon2,
        password_hash::{PasswordVerifier, phc::PasswordHash},
    };

    let workspace = tempfile::tempdir().unwrap();
    let snapshot = workspace.path().join("backup.sqlite");
    let journal = hindsight::open(&snapshot).await.unwrap();
    sqlx::query("INSERT INTO days(day, note) VALUES ('2030-01-02', 'Paper stars')")
        .execute(&journal)
        .await
        .unwrap();
    journal.close().await;

    let first = workspace.path().join("first");
    let second = workspace.path().join("second");
    assert!(prepare(&snapshot, &first).status.success());
    assert!(prepare(&snapshot, &second).status.success());
    let first_id = fs::read_to_string(first.join("instance-id")).unwrap();
    let second_id = fs::read_to_string(second.join("instance-id")).unwrap();
    assert_ne!(first_id, second_id);
    let first_id = first_id.trim();
    let second_id = second_id.trim();

    // A directory made with hard links still shares the underlying database.
    let linked = workspace.path().join("hard-link-copy");
    fs::create_dir(&linked).unwrap();
    fs::set_permissions(&linked, fs::Permissions::from_mode(0o700)).unwrap();
    fs::copy(second.join("instance-id"), linked.join("instance-id")).unwrap();
    fs::hard_link(second.join("journal.sqlite"), linked.join("journal.sqlite")).unwrap();
    assert!(
        !enroll(
            &linked,
            second_id,
            b"fictional lighthouse pass\nfictional lighthouse pass\n"
        )
        .wait_with_output()
        .unwrap()
        .status
        .success()
    );
    fs::remove_file(linked.join("journal.sqlite")).unwrap();

    let failures: &[(&str, &[u8])] = &[
        (
            second_id,
            b"fictional lighthouse pass\nfictional lighthouse pass\n",
        ),
        (
            first_id,
            b"fictional lighthouse pass\nfictional mountain pass\n",
        ),
        (first_id, b"short word\nshort word\n"),
    ];
    for (instance, input) in failures {
        let failure = enroll(&first, instance, input).wait_with_output().unwrap();
        assert!(!failure.status.success());
        assert!(failure.stdout.is_empty());
    }

    // Passing the right marker is insufficient if a different valid database
    // has been placed beside it.
    fs::copy(second.join("journal.sqlite"), first.join("journal.sqlite")).unwrap();
    assert!(
        !enroll(
            &first,
            first_id,
            b"fictional lighthouse pass\nfictional lighthouse pass\n"
        )
        .wait_with_output()
        .unwrap()
        .status
        .success()
    );
    let password_a = b"fictional lighthouse pass";
    let password_b = b"fictional mountain pass";
    let trial_a = enroll(
        &second,
        second_id,
        b"fictional lighthouse pass\nfictional lighthouse pass\n",
    );
    let trial_b = enroll(
        &second,
        second_id,
        b"fictional mountain pass\nfictional mountain pass\n",
    );
    let a = trial_a.wait_with_output().unwrap();
    let b = trial_b.wait_with_output().unwrap();
    assert_ne!(a.status.success(), b.status.success());
    for output in [&a, &b] {
        assert!(!String::from_utf8_lossy(&output.stdout).contains("fictional"));
        assert!(!String::from_utf8_lossy(&output.stderr).contains("fictional"));
    }

    let file = second.join("journal.sqlite");
    let mut connection = SqliteConnectOptions::new()
        .filename(&file)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    let state: (String, String, i64) = sqlx::query_as(
        "SELECT state, password_verifier, credential_revision FROM accounts WHERE role = 'owner'",
    )
    .fetch_one(&mut connection)
    .await
    .unwrap();
    assert_eq!(state.0, "active");
    assert_eq!(state.2, 1);
    assert!(state.1.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
    let verifier = PasswordHash::new(&state.1).unwrap();
    assert_eq!(
        Argon2::default()
            .verify_password(password_a, &verifier)
            .is_ok(),
        a.status.success()
    );
    assert_eq!(
        Argon2::default()
            .verify_password(password_b, &verifier)
            .is_ok(),
        b.status.success()
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT note FROM days WHERE account_id = 1")
            .fetch_one(&mut connection)
            .await
            .unwrap(),
        "Paper stars"
    );
    assert!(hindsight::open(&file).await.is_err());
}

#[tokio::test]
async fn command_prepares_a_new_verified_copy_without_enabling_it() {
    let workspace = tempfile::tempdir().unwrap();
    let snapshot = workspace.path().join("backup #?%.sqlite");
    let journal = hindsight::open(&snapshot).await.unwrap();
    sqlx::query(include_str!("../migrations/009_habit_order.sql"))
        .execute(&journal)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO habits VALUES (1,'Alpha','2030-01-01',NULL),(2,'Bravo','2030-01-01',NULL);
         INSERT INTO habit_order VALUES (1,1),(2,0);
         INSERT INTO days(day, note, happiness) VALUES ('2030-01-02', 'Paper stars', 7);
         INSERT INTO measurements(day, metric, amount, unit, source, state)
             VALUES ('2030-01-02', 'steps', 0, 'steps', 'sample', 'current');
         INSERT INTO events(id, kind, label, start_day)
             VALUES (31, 'event', 'Removed fixture', '2030-01-02');
         DELETE FROM events WHERE id = 31;",
    )
    .execute(&journal)
    .await
    .unwrap();
    journal.close().await;
    let original = fs::read(&snapshot).unwrap();
    let destination = workspace.path().join("prepared");
    let result = prepare(&snapshot, &destination);
    assert!(result.status.success(), "{result:?}");
    assert!(result.stderr.is_empty());

    let prepared = destination.join("journal.sqlite");
    let identity = destination.join("instance-id");
    for (path, mode) in [
        (&destination, 0o700),
        (&prepared, 0o600),
        (&identity, 0o600),
    ] {
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, mode);
    }
    let instance = fs::read_to_string(&identity).unwrap();
    assert_eq!(instance.trim().len(), 32);
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        format!("Prepared household journal. Instance ID: {instance}")
    );
    let mut copy = SqliteConnectOptions::new()
        .filename(&prepared)
        .read_only(true)
        .connect()
        .await
        .unwrap();
    let ordered: Vec<i64> =
        sqlx::query_scalar("SELECT habit_id FROM habit_order ORDER BY position")
            .fetch_all(&mut copy)
            .await
            .unwrap();
    assert_eq!(ordered, [2, 1]);
    let marker: (String, i64) =
        sqlx::query_as("SELECT instance_id, owner_id FROM household_instance")
            .fetch_one(&mut copy)
            .await
            .unwrap();
    assert_eq!(marker, (instance.trim().to_owned(), 1));
    let day: (String, String, Option<String>, String, i64) = sqlx::query_as(
        "SELECT login, state, password_verifier, note, total
         FROM accounts
         JOIN days ON days.account_id = accounts.id
         JOIN steps ON steps.account_id = days.account_id AND steps.day = days.day",
    )
    .fetch_one(&mut copy)
    .await
    .unwrap();
    assert_eq!(
        day,
        (
            "sample.owner".into(),
            "pending".into(),
            None,
            "Paper stars".into(),
            0
        )
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&mut copy)
            .await
            .unwrap(),
        8
    );
    assert!(!prepare(&snapshot, &destination).status.success());
    assert_eq!(fs::read_to_string(identity).unwrap(), instance);
    assert_eq!(fs::read(&snapshot).unwrap(), original);
    assert!(hindsight::open(&prepared).await.is_err());
}

#[tokio::test]
async fn command_can_prepare_a_journal_that_has_never_had_timeline_events() {
    let workspace = tempfile::tempdir().unwrap();
    let snapshot = workspace.path().join("backup.sqlite");
    let journal = hindsight::open(&snapshot).await.unwrap();
    sqlx::query("INSERT INTO days(day, note) VALUES ('2030-01-02', 'Paper stars')")
        .execute(&journal)
        .await
        .unwrap();
    assert!(
        sqlx::query("SELECT seq FROM sqlite_sequence WHERE name = 'events'")
            .fetch_optional(&journal)
            .await
            .unwrap()
            .is_none()
    );
    journal.close().await;
    for sidecar in [
        "backup.sqlite-journal",
        "backup.sqlite-wal",
        "backup.sqlite-shm",
    ] {
        let destination = workspace.path().join(sidecar);
        assert!(!prepare(&snapshot, &destination).status.success());
        assert!(!destination.exists());
    }
    let destination = workspace.path().join("prepared");
    let result = prepare(&snapshot, &destination);
    assert!(result.status.success(), "{result:?}");
    assert!(destination.join("instance-id").exists());
}

#[tokio::test]
async fn command_refuses_aliases_sidecars_and_unsupported_snapshots() {
    let workspace = tempfile::tempdir().unwrap();
    let snapshot = workspace.path().join("backup.sqlite");
    let journal = hindsight::open(&snapshot).await.unwrap();
    sqlx::query("PRAGMA user_version = 6")
        .execute(&journal)
        .await
        .unwrap();
    journal.close().await;
    let original = fs::read(&snapshot).unwrap();
    let alias = workspace.path().join("alias.sqlite");
    let destination = workspace.path().join("prepared");
    symlink(&snapshot, &alias).unwrap();
    assert!(!prepare(&alias, &destination).status.success());
    assert!(!destination.exists());
    let sidecar = workspace.path().join("backup.sqlite-wal");
    fs::write(&sidecar, "fictional").unwrap();
    assert!(!prepare(&snapshot, &destination).status.success());
    assert!(!destination.exists());
    fs::remove_file(sidecar).unwrap();
    assert!(!prepare(&snapshot, &destination).status.success());
    assert!(!destination.join("instance-id").exists());
    assert_eq!(fs::read(snapshot).unwrap(), original);
}

#[tokio::test]
async fn command_keeps_failed_preparation_unmarked() {
    let workspace = tempfile::tempdir().unwrap();
    let snapshot = workspace.path().join("backup.sqlite");
    let journal = hindsight::open(&snapshot).await.unwrap();
    journal.close().await;
    let destination = workspace.path().join("empty-attempt");
    assert!(!prepare(&snapshot, &destination).status.success());
    assert!(!destination.join("instance-id").exists());

    let journal = hindsight::open(&snapshot).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO days(day, note) VALUES ('2030-01-02', 'Paper stars');
         CREATE TABLE unexpected (body TEXT);",
    )
    .execute(&journal)
    .await
    .unwrap();
    journal.close().await;
    let original = fs::read(&snapshot).unwrap();
    let destination = workspace.path().join("unexpected-schema-attempt");
    assert!(!prepare(&snapshot, &destination).status.success());
    assert!(!destination.join("instance-id").exists());
    assert_eq!(fs::read(&snapshot).unwrap(), original);

    let journal = hindsight::open(&snapshot).await.unwrap();
    sqlx::raw_sql(
        "DROP TABLE unexpected; ALTER TABLE days ADD COLUMN account_id INTEGER DEFAULT 17;",
    )
    .execute(&journal)
    .await
    .unwrap();
    journal.close().await;
    let original = fs::read(&snapshot).unwrap();
    let destination = workspace.path().join("unexpected-column-attempt");
    assert!(!prepare(&snapshot, &destination).status.success());
    assert!(!destination.join("instance-id").exists());
    assert_eq!(fs::read(snapshot).unwrap(), original);
}

#[tokio::test]
async fn adoption_preserves_the_legacy_journal_and_scopes_owned_keys() {
    let directory = tempfile::tempdir().unwrap();
    let journal = hindsight::open(&directory.path().join("journal.sqlite"))
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO rating_scales VALUES (2, 0, 9);
         INSERT INTO days(day, note, happiness, scale) VALUES ('2030-01-02', 'Paper stars', 7, 2);
         INSERT INTO habits VALUES (12, 'Fold paper', '2030-01-01', '2030-01-04');
         INSERT INTO habit_outcomes VALUES (12, '2030-01-03', 'skipped');
         INSERT INTO tags VALUES ('craft', 'Craft');
         INSERT INTO day_tags VALUES ('2030-01-03', 'craft');
         UPDATE questions SET wording = 'What did you make?', archived = 1 WHERE id = 1;
         INSERT INTO question_wordings VALUES (1, 'What did you make?');
         INSERT INTO reflections VALUES ('2030-01-03', 1, 'What surprised you?', 'A paper star');
         INSERT INTO measurements VALUES
             (3, '2030-01-02', 'steps', 25, 'steps', 'sample',
                 '2030-01-02T00:00:00+01:00', '2030-01-02T18:00:00Z', 'retired'),
             (5, '2030-01-02', 'steps', NULL, 'steps', 'manual', NULL, NULL, 'current'),
             (8, '2030-01-03', 'energy', 0, 'kcal', 'sample',
                 '2030-01-03T00:00:00+01:00', '2030-01-03T18:00:00Z', 'current'),
             (9, '2030-01-03', 'weight', 65000, 'kg', 'sample', NULL,
                 '2030-01-03T18:00:00Z', 'retired'),
             (11, '2030-01-03', 'weight', 65000, 'kg', 'sample',
                 '2030-01-03T08:00:00+01:00', '2030-01-03T18:00:00Z', 'current');
         INSERT INTO events VALUES
             (6, 'period', 'Paper folding week', '2030-01-01', NULL),
             (93, 'event', 'Removed', '2030-01-03', NULL);
         DELETE FROM events WHERE id = 93;",
    )
    .execute(&journal)
    .await
    .unwrap();

    let mut transaction = journal.begin().await.unwrap();
    let projections = [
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
    let mut legacy = Vec::new();
    for (table, columns) in projections {
        let rows: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT json_array({columns}) FROM {table} ORDER BY 1"
        ))
        .fetch_all(&mut *transaction)
        .await
        .unwrap();
        legacy.push(rows);
    }
    sqlx::raw_sql(
        "CREATE TABLE accounts (id INTEGER PRIMARY KEY) STRICT;
         INSERT INTO accounts VALUES (42), (51);
         CREATE TEMP TABLE owner_adoption_target (account_id INTEGER NOT NULL) STRICT;",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();

    assert!(
        sqlx::raw_sql(ADOPT_OWNER)
            .execute(&mut *transaction)
            .await
            .is_err(),
        "adoption needs an explicit owner"
    );
    transaction.rollback().await.unwrap();
    let mut transaction = journal.begin().await.unwrap();
    sqlx::raw_sql(
        "CREATE TABLE accounts (id INTEGER PRIMARY KEY) STRICT;
         INSERT INTO accounts VALUES (42), (51);
         CREATE TEMP TABLE owner_adoption_target (account_id INTEGER NOT NULL) STRICT;
         INSERT INTO owner_adoption_target VALUES (42);",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();
    sqlx::raw_sql(ADOPT_OWNER)
        .execute(&mut *transaction)
        .await
        .unwrap();
    for ((table, columns), expected) in projections.into_iter().zip(legacy) {
        let rows: Vec<(i64, String)> = sqlx::query_as(&format!(
            "SELECT account_id, json_array({columns}) FROM {table} ORDER BY 2"
        ))
        .fetch_all(&mut *transaction)
        .await
        .unwrap();
        assert_eq!(
            rows,
            expected
                .into_iter()
                .map(|row| (42, row))
                .collect::<Vec<_>>(),
            "{table}"
        );
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA user_version")
            .fetch_one(&mut *transaction)
            .await
            .unwrap(),
        7,
        "the caller publishes the version only after verification"
    );

    for invalid in [
        "INSERT INTO days(account_id, day) VALUES (99, '2030-01-02')",
        "INSERT INTO habit_outcomes VALUES (51, 12, '2030-01-03', 'completed')",
        "INSERT INTO day_tags VALUES (51, '2030-01-03', 'craft')",
        "INSERT INTO question_wordings VALUES (51, 1, 'What surprised you?')",
        "INSERT INTO reflections VALUES (51, '2030-01-03', 1, 'What surprised you?', 'Other')",
    ] {
        let error = sqlx::query(invalid)
            .execute(&mut *transaction)
            .await
            .unwrap_err();
        assert!(
            error
                .as_database_error()
                .is_some_and(|error| error.is_foreign_key_violation()),
            "{invalid}: {error}"
        );
    }
    let duplicate_total = sqlx::query(
        "INSERT INTO measurements(account_id, day, metric, amount, unit, source, state)
         VALUES (42, '2030-01-03', 'energy', 0, 'kcal', 'manual', 'current')",
    )
    .execute(&mut *transaction)
    .await
    .unwrap_err();
    assert!(
        duplicate_total
            .as_database_error()
            .is_some_and(|error| error.is_unique_violation())
    );
    sqlx::raw_sql(
        "INSERT INTO days(account_id, day) VALUES (51, '2030-01-02');
         INSERT INTO tags VALUES (51, 'craft', 'Craft');
         INSERT INTO day_tags VALUES (51, '2030-01-03', 'craft');
         INSERT INTO measurements(account_id, day, metric, amount, unit, source, state)
             VALUES (51, '2030-01-03', 'energy', 0, 'kcal', 'manual', 'current');
         INSERT INTO measurements(account_id, day, metric, amount, unit, source, observed_at, state)
             VALUES (51, '2030-01-03', 'weight', 65000, 'kg', 'sample',
                 '2030-01-03T07:00:00+00:00', 'current');",
    )
    .execute(&mut *transaction)
    .await
    .unwrap();

    let event_id: i64 = sqlx::query_scalar(
        "INSERT INTO events(account_id, kind, label, start_day)
         VALUES (51, 'event', 'Origami lesson', '2030-01-03') RETURNING id",
    )
    .fetch_one(&mut *transaction)
    .await
    .unwrap();
    assert_eq!(event_id, 94);
    assert_eq!(
        sqlx::query_as::<_, (i64, i64, i64)>("SELECT * FROM rating_scales ORDER BY id")
            .fetch_all(&mut *transaction)
            .await
            .unwrap(),
        [(1, 1, 10), (2, 0, 9)]
    );
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_optional(&mut *transaction)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_all(&mut *transaction)
            .await
            .unwrap(),
        ["ok"]
    );
    sqlx::query("DROP TABLE temp.owner_adoption_target")
        .execute(&mut *transaction)
        .await
        .unwrap();
    sqlx::query("PRAGMA user_version = 8")
        .execute(&mut *transaction)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
}
