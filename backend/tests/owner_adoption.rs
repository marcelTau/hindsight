const ADOPT_OWNER: &str = include_str!("../migrations/008_adopt_owner.sql");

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
