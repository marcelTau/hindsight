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
async fn running_steps_advance_on_resync_without_reviving_old_totals() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    import(&pool, &[STEPS]).await.unwrap();
    // Earlier receivers queued every change, including ordinary increases.
    sqlx::query("INSERT INTO measurements(day,metric,amount,unit,source,observed_at,received_at,complete,state)
        SELECT day,metric,35,unit,source,observed_at,received_at,0,'pending' FROM measurements")
        .execute(&pool).await.unwrap();
    for value in [35., 42., 35., 0., 42.] {
        import(&pool, &[Sample { value, ..STEPS }]).await.unwrap();
        let view = get(&app, VIEW).await;
        assert_eq!(view["pending"], json!([]));
        assert_eq!(view["steps"]["complete"], false);
    }
    let current = get(&app, VIEW).await["steps"].clone();
    assert_eq!(current["value"], 42);
    import(
        &pool,
        &[Sample {
            value: 40.,
            ..STEPS
        }],
    )
    .await
    .unwrap();
    import(
        &pool,
        &[Sample {
            source: "other",
            value: 80.,
            ..STEPS
        }],
    )
    .await
    .unwrap();
    let review = get(&app, VIEW).await;
    assert_eq!(review["steps"], current);
    assert_eq!(review["pending"].as_array().unwrap().len(), 2);
    edit(&app, json!({"action":"confirm","id":current["id"]})).await;
    import(
        &pool,
        &[Sample {
            value: 50.,
            ..STEPS
        }],
    )
    .await
    .unwrap();
    let locked = get(&app, VIEW).await;
    assert_eq!(locked["steps"]["value"], 42);
    assert_eq!(locked["steps"]["complete"], true);
    assert_eq!(locked["pending"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn confirm_zero_and_resolve_lower_total_without_reviving_stale_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    request(&app, DAY, json!({"happiness":7,"note":"A puzzle"}), 200).await;
    import(&pool, &[STEPS, FOOD]).await.unwrap();
    let initial = get(&app, VIEW).await;
    assert_eq!(initial["steps"]["value"], 0);
    assert_eq!(initial["steps"]["observed_at"], STEPS.observed_at);
    assert_eq!(initial["steps"]["complete"], false);
    assert!(
        initial["last_import"]["energy"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
    assert_eq!(get(&app, WEEK).await["below"]["count"], 0);
    for metric in ["steps", "energy"] {
        edit(&app, json!({"action":"confirm","id":initial[metric]["id"]})).await;
    }
    import(&pool, &[FOOD, STEPS]).await.unwrap();
    let confirmed = get(&app, VIEW).await;
    assert_eq!(confirmed["energy"]["complete"], true);
    assert_eq!(confirmed["pending"], json!([]));
    assert_eq!(get(&app, WEEK).await["below"]["mean"], 7.);
    let correction = Sample {
        value: 700.5004,
        ..FOOD
    };
    for _ in 0..2 {
        import(&pool, &[correction]).await.unwrap();
    }
    let choice = get(&app, VIEW).await;
    assert_eq!(choice["energy"], confirmed["energy"]);
    assert_eq!(choice["pending"].as_array().unwrap().len(), 1);
    let id = &choice["pending"][0]["id"];
    let select = json!({"action":"accept","id":id,"replace":initial["energy"]["id"]});
    request(
        &app,
        VIEW,
        json!({"action":"accept","id":id,"replace":null}),
        409,
    )
    .await;
    let revised = edit(&app, select.clone()).await;
    assert_eq!(revised["energy"]["value"], 700.5);
    assert_eq!(revised["energy"]["complete"], false);
    assert_eq!(revised["steps"], confirmed["steps"]);
    request(&app, VIEW, select, 409).await;
    import(&pool, &[FOOD]).await.unwrap();
    let replay = get(&app, VIEW).await;
    assert_eq!(replay["energy"], revised["energy"]);
    assert_eq!(replay["pending"], json!([]));
    assert_eq!(get(&app, DAY).await["note"], "A puzzle");
}

#[tokio::test]
async fn protect_manual_values_and_clears_and_reject_stale_edits() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    request(&app, DAY, json!({"steps":10}), 200).await;
    let manual = edit(
        &app,
        json!({"action":"set","metric":"energy","value":730,"complete":false}),
    )
    .await;
    import(&pool, &[STEPS, FOOD]).await.unwrap();
    let first = get(&app, VIEW).await;
    assert_eq!(first["steps"], manual["steps"]);
    assert_eq!(first["energy"], manual["energy"]);
    let step_id = &first["pending"][0]["id"];
    request(&app, DAY, json!({"steps":null}), 200).await;
    request(
        &app,
        VIEW,
        json!({"action":"accept","id":step_id,"replace":manual["steps"]["id"]}),
        409,
    )
    .await;
    edit(&app, json!({"action":"dismiss","id":step_id})).await;
    import(&pool, &[STEPS]).await.unwrap();
    import(&pool, &[]).await.unwrap();
    let cleared = get(&app, VIEW).await;
    assert!(cleared["steps"].is_null());
    assert_eq!(cleared["pending"].as_array().unwrap().len(), 1);
    import(
        &pool,
        &[Sample {
            value: 25.,
            ..STEPS
        }],
    )
    .await
    .unwrap();
    let updated = get(&app, VIEW).await;
    assert!(updated["steps"].is_null());
    let new_id = &updated["pending"][1]["id"];
    let other = VIEW.replace("04-03", "04-04");
    request(&app, &other, json!({"action":"dismiss","id":new_id}), 409).await;
    let accepted = edit(&app, json!({"action":"accept","id":new_id,"replace":null})).await;
    assert_eq!(accepted["steps"]["value"], 25);
    assert_eq!(get(&app, DAY).await["steps"]["complete"], false);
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
    for _ in 0..2 {
        import(&pool, &[later, MASS]).await.unwrap();
    }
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
    let conflict = get(&app, VIEW).await;
    assert_eq!(conflict["weights"], weights["weights"]);
    let resolved = edit(
        &app,
        json!({"action":"accept","id":conflict["pending"][0]["id"],
        "replace":weights["weights"][0]["id"]}),
    )
    .await;
    assert_eq!(resolved["weights"][0]["value"], 61.2);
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
    let review = get(&app, VIEW).await;
    assert_eq!(review["pending"].as_array().unwrap().len(), 1);
    let cleared = edit(
        &app,
        json!({"action":"clear","id":weights["weights"][1]["id"]}),
    )
    .await;
    import(&pool, &[later, MASS]).await.unwrap();
    assert_eq!(get(&app, VIEW).await["weights"], cleared["weights"]);
}

#[tokio::test]
async fn nutrition_keeps_manual_zero_and_clears_distinct_from_missing() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    let path = "/api/v1/analytics?start=2030-04-03&end=2030-04-03";
    for (metric, unit) in [("protein", "g"), ("caffeine", "mg")] {
        assert_eq!(get(&app, path).await["days"][0][metric], Value::Null);
        let manual = edit(
            &app,
            json!({"action":"set","metric":metric,"value":0,"complete":true}),
        )
        .await;
        assert_eq!(manual[metric]["unit"], unit);
        let sample = Sample {
            metric,
            unit,
            value: 15.5,
            ..FOOD
        };
        import(&pool, &[sample]).await.unwrap();
        let report = get(&app, path).await;
        assert_eq!(
            report["days"][0][metric],
            json!({"value":0.0,"complete":true})
        );
        let cleared = edit(
            &app,
            json!({"action":"set","metric":metric,"value":null,"complete":false}),
        )
        .await;
        assert!(cleared[metric].is_null());
        import(
            &pool,
            &[Sample {
                value: 20.,
                ..sample
            }],
        )
        .await
        .unwrap();
        assert!(get(&app, VIEW).await[metric].is_null());
        assert!(get(&app, path).await["days"][0][metric].is_null());
    }
}

#[tokio::test]
async fn daily_average_respects_manual_weights_and_clears() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    let avg = Sample {
        metric: "daily_weight",
        observed_at: STEPS.observed_at,
        ..MASS
    };
    import(&pool, &[avg]).await.unwrap();
    let initial = get(&app, VIEW).await;
    let id = &initial["weights"][0]["id"];
    request(
        &app,
        VIEW,
        json!({"action":"set","id":id,"metric":"weight",
        "value":62,"unit":"kg","observed_at":null}),
        409,
    )
    .await;
    assert_eq!(get(&app, VIEW).await, initial);
    edit(
        &app,
        json!({"action":"set","metric":"weight","value":132,"unit":"lb","observed_at":null}),
    )
    .await;
    let report = get(&app, "/api/v1/analytics?start=2030-04-03&end=2030-04-03").await;
    assert_eq!(
        report["days"][0]["weights"],
        json!([{"value":132.0,"unit":"lb"}])
    );
    let cleared = edit(&app, json!({"action":"clear","id":id})).await;
    import(&pool, &[avg]).await.unwrap();
    let revised = Sample { value: 61.5, ..avg };
    import(&pool, &[revised]).await.unwrap();
    let review = get(&app, VIEW).await;
    assert_eq!(review["weights"], cleared["weights"]);
    assert_eq!(review["pending"][0]["daily_average"], true);
    assert_eq!(review["pending"][0]["value"], 61.5);
    let manual = &review["weights"][0]["id"];
    let accepted = edit(
        &app,
        json!({"action":"accept","id":review["pending"][0]["id"],"replace":manual}),
    )
    .await;
    assert_eq!(accepted["weights"].as_array().unwrap().len(), 1);
    assert_eq!(accepted["weights"][0]["value"], 61.5);
    import(&pool, &[MASS]).await.unwrap();
    assert_eq!(get(&app, VIEW).await["weights"], accepted["weights"]);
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
        json!({"action":"set","metric":"energy","value":1e20,"complete":false}),
        json!({"action":"set","metric":"weight","unit":"kg","value":1e20,"observed_at":null}),
        json!({"action":"set","metric":"steps","complete":false}),
        json!({"action":"set","metric":"energy","value":-1,"complete":false}),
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
async fn nutrition_upgrade_preserves_existing_review_and_replay_history() {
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
    import(&old, &[STEPS, MASS, FOOD]).await.unwrap();
    import(
        &old,
        &[
            Sample {
                value: 25.,
                ..STEPS
            },
            Sample {
                value: 650.,
                ..FOOD
            },
        ],
    )
    .await
    .unwrap();
    let before = get(&router(old.clone()), VIEW).await;
    assert_eq!(before["pending"].as_array().unwrap().len(), 1);
    old.close().await;
    let pool = open(&file).await.unwrap();
    let app = router(pool.clone());
    assert_eq!(get(&app, VIEW).await, before);
    import(&pool, &[STEPS, MASS]).await.unwrap();
    let after = get(&app, VIEW).await;
    for key in ["steps", "weights", "energy", "pending"] {
        assert_eq!(after[key], before[key]);
    }
    assert_eq!(get(&app, DAY).await["steps"]["total"], 25);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM measurements WHERE state='retired'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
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
    let original = snapshot(router(old.clone())).await;
    old.close().await;
    let pool = open(&file).await.unwrap();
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
    assert_eq!(snapshot(router(pool.clone())).await, original);
    let next = get(&router(pool.clone()), &VIEW.replace("04-03", "04-04")).await;
    assert!(next["steps"].is_null());
    assert_eq!(next["pending"][0]["value"], 0);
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
    assert_eq!(snapshot(router(pool)).await, original);
}
