use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use hindsight::{
    measurements::{Sample, import},
    open, router,
};
use serde_json::{Value, json};
use tower::ServiceExt;

const DAY: &str = "/api/v1/days/2030-04-03";
const VIEW: &str = "/api/v1/days/2030-04-03/measurements";
const WEEK: &str = "/api/v1/comparisons/steps?start=2030-04-03&threshold=1";
const STEPS: Sample = Sample {
    metric: "steps",
    value: 0.,
    unit: "steps",
    source: "counter",
    observed_at: "2030-04-03T00:00:00+02:00",
};
const FOOD: Sample = Sample {
    metric: "energy",
    value: 800.,
    unit: "kcal",
    source: "log",
    ..STEPS
};
const MASS: Sample = Sample {
    metric: "weight",
    value: 61.125,
    unit: "kg",
    source: "scale",
    observed_at: "2030-04-03T00:05:00+02:00",
};

async fn request(app: &Router, path: &str, data: Value, status: u16) -> Value {
    let req = Request::builder()
        .method(if data.is_null() { "GET" } else { "PATCH" })
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(data.to_string()))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), status);
    serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap()
}
async fn get(app: &Router, path: &str) -> Value {
    request(app, path, Value::Null, 200).await
}
async fn edit(app: &Router, data: Value) -> Value {
    request(app, VIEW, data, 200).await
}

#[tokio::test]
async fn latest_steps_can_decrease_change_source_or_restore_an_old_value() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    let mut previous = Value::Null;
    for (source, value) in [
        ("counter", 35),
        ("counter", 42),
        ("counter", 35),
        ("counter", 0),
        ("other", 80),
        ("counter", 35),
    ] {
        let sample = Sample {
            source,
            value: f64::from(value),
            ..STEPS
        };
        import(&pool, &[sample]).await.unwrap();
        let view = get(&app, VIEW).await;
        let current = &view["steps"];
        assert_eq!(current["value"], value);
        assert_eq!(current["source"], source);
        assert_ne!(current["id"], previous);
        assert!(current.get("complete").is_none());
        assert!(view.get("pending").is_none());
        import(&pool, &[sample]).await.unwrap();
        assert_eq!(get(&app, VIEW).await["steps"]["id"], current["id"]);
        previous = current["id"].clone();
    }
}

#[tokio::test]
async fn imported_zero_counts_and_lower_calorie_total_keeps_omitted_steps() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    request(&app, DAY, json!({"happiness":7,"note":"A puzzle"}), 200).await;
    import(&pool, &[STEPS, FOOD]).await.unwrap();
    let initial = get(&app, VIEW).await;
    assert_eq!(initial["steps"]["value"], 0);
    assert_eq!(initial["steps"]["observed_at"], STEPS.observed_at);
    assert!(
        initial["last_import"]["energy"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
    assert_eq!(get(&app, WEEK).await["below"]["count"], 1);
    assert_eq!(get(&app, WEEK).await["below"]["mean"], 7.);
    let correction = Sample {
        value: 700.5004,
        ..FOOD
    };
    import(&pool, &[correction]).await.unwrap();
    let revised = get(&app, VIEW).await;
    assert_eq!(revised["energy"]["value"], 700.5);
    assert_eq!(revised["steps"], initial["steps"]);
    import(&pool, &[correction]).await.unwrap();
    assert_eq!(
        get(&app, VIEW).await["energy"]["id"],
        revised["energy"]["id"]
    );
    import(&pool, &[FOOD]).await.unwrap();
    assert_eq!(get(&app, VIEW).await["energy"]["value"], 800.0);
    assert_eq!(get(&app, DAY).await["note"], "A puzzle");
}

#[tokio::test]
async fn manual_values_imports_and_clears_follow_the_latest_action() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    import(&pool, &[STEPS, FOOD]).await.unwrap();
    request(&app, DAY, json!({"steps":10}), 200).await;
    let amount = json!({"action":"set","metric":"energy","value":730});
    let manual = edit(&app, amount.clone()).await;
    assert_eq!(manual["steps"]["value"], 10);
    assert_eq!(manual["energy"]["value"], 730.0);
    assert_eq!(
        edit(&app, amount).await["energy"]["id"],
        manual["energy"]["id"]
    );
    import(&pool, &[STEPS, FOOD]).await.unwrap();
    let uploaded = get(&app, VIEW).await;
    assert_eq!(uploaded["steps"]["value"], 0);
    assert_eq!(uploaded["steps"]["source"], STEPS.source);
    assert_eq!(uploaded["energy"]["value"], 800.0);
    request(&app, DAY, json!({"steps":null}), 200).await;
    import(&pool, &[]).await.unwrap();
    let cleared = get(&app, VIEW).await;
    assert!(cleared["steps"].is_null());
    assert_eq!(cleared["energy"], uploaded["energy"]);
    import(&pool, &[STEPS]).await.unwrap();
    let restored = get(&app, VIEW).await;
    assert_eq!(restored["steps"]["value"], 0);
    assert_eq!(restored["energy"], uploaded["energy"]);
    assert!(get(&app, DAY).await["steps"].get("complete").is_none());
}

#[tokio::test]
async fn weight_identity_uses_instant_and_preserves_local_date() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    let later = Sample {
        observed_at: "2030-04-03T18:02:00+02:00",
        value: 61.5,
        ..MASS
    };
    import(&pool, &[later, MASS]).await.unwrap();
    let initial = get(&app, VIEW).await;
    import(
        &pool,
        &[Sample {
            observed_at: "2030-04-02T22:05:00+00:00",
            ..MASS
        }],
    )
    .await
    .unwrap();
    let weights = get(&app, VIEW).await;
    assert_eq!(weights["weights"], initial["weights"]);
    assert_eq!(weights["weights"].as_array().unwrap().len(), 2);
    assert_eq!(weights["weights"][0]["value"], 61.125);
    let blank = get(&app, &VIEW.replace("04-03", "04-02")).await;
    assert_eq!(blank["weights"], json!([]));
    assert!(blank["steps"].is_null() && blank["energy"].is_null());
    import(
        &pool,
        &[Sample {
            value: 61.2,
            ..MASS
        }],
    )
    .await
    .unwrap();
    let resolved = get(&app, VIEW).await;
    assert_eq!(resolved["weights"][0]["value"], 61.2);
    assert_eq!(resolved["weights"][1], weights["weights"][1]);
    let corrected = edit(
        &app,
        json!({"action":"set","id":resolved["weights"][0]["id"],"metric":"weight",
        "unit":"lb","value":130,"observed_at":null}),
    )
    .await;
    assert_eq!(corrected["weights"][0]["source"], "manual");
    assert_eq!(corrected["weights"][1], weights["weights"][1]);
    import(
        &pool,
        &[Sample {
            observed_at: "2030-04-03T07:00:00+02:00",
            ..MASS
        }],
    )
    .await
    .unwrap();
    let individual = get(&app, VIEW).await;
    assert_eq!(individual["weights"].as_array().unwrap().len(), 3);
    assert_eq!(individual["weights"][0], corrected["weights"][0]);
    assert_eq!(individual["weights"][2], corrected["weights"][1]);
    let cleared = edit(
        &app,
        json!({"action":"clear","id":weights["weights"][1]["id"]}),
    )
    .await;
    assert_eq!(cleared["weights"].as_array().unwrap().len(), 2);
    import(&pool, &[later, MASS]).await.unwrap();
    let restored = get(&app, VIEW).await;
    assert_eq!(restored["weights"].as_array().unwrap().len(), 4);
    assert_eq!(restored["weights"][1]["value"], 61.125);
    assert_eq!(restored["weights"][3]["value"], 61.5);
}

#[tokio::test]
async fn nutrition_keeps_manual_zero_and_clears_distinct_from_missing() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    let path = "/api/v1/analytics?start=2030-04-03&end=2030-04-03";
    for (metric, unit) in [("protein", "g"), ("caffeine", "mg")] {
        assert_eq!(get(&app, path).await["days"][0][metric], Value::Null);
        let manual = edit(&app, json!({"action":"set","metric":metric,"value":0})).await;
        assert_eq!(manual[metric]["unit"], unit);
        assert_eq!(
            get(&app, path).await["days"][0][metric],
            json!({"value":0.0})
        );
        let sample = Sample {
            metric,
            unit,
            value: 15.5,
            ..FOOD
        };
        import(&pool, &[sample]).await.unwrap();
        assert_eq!(
            get(&app, path).await["days"][0][metric],
            json!({"value":15.5})
        );
        let cleared = edit(&app, json!({"action":"set","metric":metric,"value":null})).await;
        assert!(cleared[metric].is_null());
        assert!(get(&app, path).await["days"][0][metric].is_null());
        import(&pool, &[sample]).await.unwrap();
        assert_eq!(
            get(&app, path).await["days"][0][metric],
            json!({"value":15.5})
        );
    }
}

#[tokio::test]
async fn daily_average_supersedes_prior_weights_and_yields_to_a_later_reading() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    let avg = Sample {
        metric: "daily_weight",
        observed_at: STEPS.observed_at,
        value: 61.5,
        ..MASS
    };
    let manual =
        json!({"action":"set","metric":"weight","value":132,"unit":"lb","observed_at":null});
    edit(&app, manual.clone()).await;
    import(&pool, &[MASS]).await.unwrap();
    assert_eq!(
        get(&app, VIEW).await["weights"].as_array().unwrap().len(),
        2
    );
    import(&pool, &[avg]).await.unwrap();
    let summary = get(&app, VIEW).await;
    assert_eq!(summary["weights"].as_array().unwrap().len(), 1);
    assert_eq!(summary["weights"][0]["value"], 61.5);
    assert_eq!(summary["weights"][0]["daily_average"], true);
    import(&pool, &[avg]).await.unwrap();
    assert_eq!(get(&app, VIEW).await["weights"], summary["weights"]);
    let report_path = "/api/v1/analytics?start=2030-04-03&end=2030-04-03";
    assert_eq!(
        get(&app, report_path).await["days"][0]["weights"],
        json!([{"value":61.5,"unit":"kg"}])
    );
    let edited = edit(&app, manual).await;
    assert_eq!(edited["weights"].as_array().unwrap().len(), 1);
    assert_eq!(
        get(&app, report_path).await["days"][0]["weights"],
        json!([{"value":132.0,"unit":"lb"}])
    );
    import(&pool, &[avg]).await.unwrap();
    let restored = get(&app, VIEW).await;
    assert_eq!(restored["weights"].as_array().unwrap().len(), 1);
    assert_eq!(restored["weights"][0]["daily_average"], true);
    import(&pool, &[MASS]).await.unwrap();
    let timed = get(&app, VIEW).await;
    assert_eq!(timed["weights"].as_array().unwrap().len(), 1);
    assert_eq!(timed["weights"][0]["observed_at"], MASS.observed_at);
}

#[tokio::test]
async fn invalid_input_rolls_back_even_after_a_valid_sample() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    let before = get(&app, VIEW).await;
    for sample in [FOOD, MASS] {
        let huge = Sample {
            value: 1e20,
            ..sample
        };
        assert!(import(&pool, &[STEPS, huge]).await.is_err());
    }
    for invalid in [
        FOOD,
        Sample {
            value: 1.5,
            ..STEPS
        },
        Sample {
            unit: "lb",
            ..STEPS
        },
        Sample {
            value: f64::NAN,
            ..MASS
        },
        Sample { value: 0., ..MASS },
        Sample {
            source: "manual",
            ..MASS
        },
        Sample {
            observed_at: "2030-04-03T08:30:00+02:00",
            ..STEPS
        },
        Sample {
            observed_at: "2030-04-03T00:00:00",
            ..MASS
        },
    ] {
        assert!(import(&pool, &[FOOD, invalid]).await.is_err());
    }
    for body in [
        json!({"action":"set","metric":"energy","value":1e20}),
        json!({"action":"set","metric":"weight","unit":"kg","value":1e20,"observed_at":null}),
        json!({"action":"set","metric":"steps"}),
        json!({"action":"set","metric":"steps","value":5,"complete":false}),
        json!({"action":"confirm","id":1}),
        json!({"action":"accept","id":1,"replace":null}),
        json!({"action":"dismiss","id":1}),
        json!({"action":"set","metric":"energy","value":-1}),
        json!({"action":"set","metric":"weight","unit":"kg","value":72,"observed_at":"2030-04-04T00:00:00+00:00"}),
        json!({"action":"clear","id":2,"note":"unexpected"}),
    ] {
        request(&app, VIEW, body, 422).await;
    }
    assert_eq!(get(&app, VIEW).await, before);
    import(
        &pool,
        &[Sample {
            value: 1.0005,
            ..FOOD
        }],
    )
    .await
    .unwrap();
    assert_eq!(get(&app, VIEW).await["energy"]["value"], 1.001);
}

#[tokio::test]
async fn legacy_measurements_keep_the_latest_active_reading_and_retired_history() {
    for version in [5, 6] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("journal.sqlite");
        let old = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&file)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        for migration in [
            include_str!("../migrations/001_init.sql"),
            include_str!("../migrations/002_habits.sql"),
            include_str!("../migrations/003_writing.sql"),
            include_str!("../migrations/004_measurements.sql"),
            include_str!("../migrations/005_events.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&old).await.unwrap();
        }
        if version == 6 {
            sqlx::raw_sql(include_str!("../migrations/006_nutrition.sql"))
                .execute(&old)
                .await
                .unwrap();
        }
        sqlx::raw_sql(
            "INSERT INTO measurements(id,day,metric,amount,unit,source,observed_at,received_at,complete,state) VALUES
                (1,'2030-04-03','steps',40,'steps','counter','2030-04-03T00:00:00+02:00','2030-04-05T09:00:00Z',1,'current'),
                (2,'2030-04-03','steps',25,'steps','counter','2030-04-03T00:00:00+02:00','2030-04-04T09:00:00Z',0,'pending'),
                (3,'2030-04-03','steps',15,'steps','counter','2030-04-03T00:00:00+02:00','2030-04-05T08:00:00Z',0,'pending'),
                (4,'2030-04-03','steps',10,'steps','counter','2030-04-03T00:00:00+02:00','2030-04-06T09:00:00Z',0,'retired'),
                (5,'2030-04-03','energy',650000,'kcal','log','2030-04-03T00:00:00+02:00','2030-04-03T09:00:00Z',0,'pending'),
                (6,'2030-04-03','energy',NULL,'kcal','manual',NULL,NULL,0,'current'),
                (7,'2030-04-03','weight',61125,'kg','scale','2030-04-03T00:05:00+02:00','2030-04-03T09:00:00Z',1,'current'),
                (8,'2030-04-03','weight',61500,'kg','scale','2030-04-03T18:02:00+02:00','2030-04-03T09:00:00Z',1,'current'),
                (9,'2030-04-03','weight',61200,'kg','scale','2030-04-03T00:05:00+02:00','2030-04-03T10:00:00Z',1,'pending'),
                (10,'2030-04-04','weight',61000,'kg','scale','2030-04-04T01:00:00+02:00','2030-04-04T09:00:00Z',1,'current'),
                (11,'2030-04-04','weight',61300,'kg','scale',NULL,'2030-04-04T10:00:00Z',1,'pending'),
                (12,'2030-04-05','weight',61500,'kg','scale',NULL,'2030-04-05T09:00:00Z',1,'current'),
                (13,'2030-04-05','weight',61250,'kg','scale','2030-04-05T01:00:00+02:00','2030-04-05T10:00:00Z',1,'pending');",
        )
        .execute(&old)
        .await
        .unwrap();
        old.close().await;

        let pool = open(&file).await.unwrap();
        let app = router(pool.clone());
        let upgraded_version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(upgraded_version, 7);
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info('measurements')")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert!(!columns.iter().any(|column| column == "complete"));
        let states: Vec<(i64, String)> =
            sqlx::query_as("SELECT id, state FROM measurements ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            states
                .iter()
                .filter(|(_, state)| state == "current")
                .map(|(id, _)| *id)
                .collect::<Vec<_>>(),
            [3, 6, 8, 9, 11, 13]
        );
        assert_eq!(
            states
                .iter()
                .filter(|(_, state)| state == "retired")
                .count(),
            7
        );
        let view = get(&app, VIEW).await;
        assert_eq!(view["steps"]["id"], 3);
        assert_eq!(view["steps"]["value"], 15);
        assert!(view["energy"].is_null());
        assert_eq!(view["weights"][0]["id"], 9);
        assert_eq!(view["weights"][1]["id"], 8);
        assert_eq!(
            get(&app, &VIEW.replace("04-03", "04-04")).await["weights"][0]["daily_average"],
            true
        );
        assert_eq!(
            get(&app, &VIEW.replace("04-03", "04-05")).await["weights"][0]["observed_at"],
            "2030-04-05T01:00:00+02:00"
        );
        assert!(view.get("pending").is_none());

        import(
            &pool,
            &[Sample {
                value: 10.,
                ..STEPS
            }],
        )
        .await
        .unwrap();
        assert_eq!(get(&app, DAY).await["steps"]["total"], 10);
        assert_ne!(get(&app, VIEW).await["steps"]["id"], 4);
    }
}

#[tokio::test]
async fn upgrade_populated_journal_restart_and_restore() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("journal.sqlite");
    let backup = dir.path().join("backup.sqlite");
    let old = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&file)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    for migration in [
        include_str!("../migrations/001_init.sql"),
        include_str!("../migrations/002_habits.sql"),
        include_str!("../migrations/003_writing.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&old).await.unwrap();
    }
    sqlx::raw_sql("INSERT INTO days(day,note,happiness) VALUES('2030-04-03','Example',8);
        INSERT INTO steps(day,total,source,complete) VALUES('2030-04-03',0,'manual',1),('2030-04-04',NULL,'manual',1);
        INSERT INTO habits(id,name,start_day) VALUES(1,'Example','2030-04-01');
        INSERT INTO habit_outcomes VALUES(1,'2030-04-03','completed');
        INSERT INTO tags VALUES('example','Example');
        INSERT INTO day_tags VALUES('2030-04-03','example');
        INSERT INTO reflections SELECT '2030-04-03',id,wording,'Example answer' FROM questions WHERE id=1;")
        .execute(&old).await.unwrap();
    let snapshot = |app: Router| async move {
        [
            get(&app, DAY).await,
            get(&app, WEEK).await,
            get(&app, &format!("{DAY}/habits")).await,
        ]
    };
    old.close().await;
    let pool = open(&file).await.unwrap();
    let original = snapshot(router(pool.clone())).await;
    assert_eq!(original[0]["note"], "Example");
    assert_eq!(original[0]["happiness"], 8);
    assert_eq!(original[0]["steps"]["total"], 0);
    assert_eq!(original[0]["tags"][0], "Example");
    assert_eq!(original[0]["reflections"][0]["answer"], "Example answer");
    assert_eq!(original[1]["below"]["count"], 1);
    assert_eq!(original[2]["habits"][0]["outcome"], "completed");
    assert!(get(&router(pool.clone()), &VIEW.replace("04-03", "04-04")).await["steps"].is_null());
    import(
        &pool,
        &[
            FOOD,
            MASS,
            Sample { value: 3., ..STEPS },
            Sample {
                observed_at: "2030-04-04T00:00:00+02:00",
                ..STEPS
            },
        ],
    )
    .await
    .unwrap();
    let updated = snapshot(router(pool.clone())).await;
    assert_eq!(updated[0]["steps"]["total"], 3);
    assert_eq!(updated[0]["note"], original[0]["note"]);
    assert_eq!(updated[0]["tags"], original[0]["tags"]);
    assert_eq!(updated[0]["reflections"], original[0]["reflections"]);
    assert_eq!(updated[1]["at_or_above"]["count"], 1);
    assert_eq!(updated[2], original[2]);
    let next = get(&router(pool.clone()), &VIEW.replace("04-03", "04-04")).await;
    assert_eq!(next["steps"]["value"], 0);
    let expected = get(&router(pool.clone()), VIEW).await;
    pool.close().await;
    std::fs::copy(&file, &backup).unwrap();

    let pool = open(&file).await.unwrap();
    assert_eq!(get(&router(pool.clone()), VIEW).await, expected);
    edit(
        &router(pool.clone()),
        json!({"action":"clear","id":expected["weights"][0]["id"]}),
    )
    .await;
    pool.close().await;
    std::fs::copy(&backup, &file).unwrap();
    let pool = open(&file).await.unwrap();
    assert_eq!(get(&router(pool.clone()), VIEW).await, expected);
    import(&pool, &[MASS, FOOD]).await.unwrap();
    assert_eq!(
        get(&router(pool.clone()), VIEW).await["weights"],
        expected["weights"]
    );
    assert_eq!(snapshot(router(pool)).await, updated);
}
