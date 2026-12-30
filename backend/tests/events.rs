use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request},
};
use hindsight::{open, router};
use serde_json::{Value, json};
use tower::ServiceExt;

const EVENTS: &str = "/api/v1/events";
const RANGE: &str = "/api/v1/events?start=2031-02-04&end=2031-02-08";
const DAY: &str = "/api/v1/days/2031-02-04";
const ANALYTICS: &str = "/api/v1/analytics?start=2031-02-04&end=2031-02-08";

async fn request(app: &Router, method: Method, path: &str, body: Body, status: u16) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method.clone())
                .uri(path)
                .header("content-type", "application/json")
                .body(body)
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), status, "{method} {path}");
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    if status == 204 {
        assert!(body.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&body).unwrap()
}

async fn get(app: &Router, path: &str) -> Value {
    request(app, Method::GET, path, Body::empty(), 200).await
}

async fn create(app: &Router, body: Value) -> Value {
    request(app, Method::POST, EVENTS, body.to_string().into(), 201).await
}

async fn patch(app: &Router, path: &str, body: Value, status: u16) -> Value {
    request(app, Method::PATCH, path, body.to_string().into(), status).await
}

#[tokio::test]
async fn lists_all_inclusive_overlaps_with_original_dates_and_stable_order() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(open(&dir.path().join("journal.sqlite")).await.unwrap());
    let last_day = create(
        &app,
        json!({"kind":"event","label":"First sketch","start_day":"2031-02-08","end_day":null}),
    )
    .await;
    let ends_at_start = create(
        &app,
        json!({
            "kind":"period","label":"Workshop","start_day":"2031-02-01","end_day":"2031-02-04"
        }),
    )
    .await;
    let open_period = create(
        &app,
        json!({"kind":"period","label":"Reading season","start_day":"2031-02-01"}),
    )
    .await;
    let first_day = create(
        &app,
        json!({"kind":"event","label":"Morning sketch","start_day":"2031-02-04"}),
    )
    .await;
    let same_day = create(
        &app,
        json!({
            "kind":"period","label":"Exhibit","start_day":"2031-02-04","end_day":"2031-02-04"
        }),
    )
    .await;

    for outside in [
        json!({"kind":"event","label":"Previous sketch","start_day":"2031-02-03"}),
        json!({"kind":"period","label":"Session","start_day":"2031-02-01","end_day":"2031-02-03"}),
        json!({"kind":"period","label":"Later season","start_day":"2031-02-09"}),
    ] {
        create(&app, outside).await;
    }

    assert_eq!(first_day["end_day"], Value::Null);
    assert_eq!(open_period["end_day"], Value::Null);
    assert_eq!(
        get(&app, RANGE).await,
        json!({"start":"2031-02-04","end":"2031-02-08",
               "events":[ends_at_start,open_period,first_day,same_day,last_day]})
    );
    assert_eq!(
        get(&app, "/api/v1/events?start=2031-02-08&end=2031-02-08").await["events"],
        json!([open_period, last_day])
    );
}

#[tokio::test]
async fn patches_atomically_and_can_reopen_remove_and_recreate() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(open(&dir.path().join("journal.sqlite")).await.unwrap());
    let original = create(&app, json!({
        "kind":"period","label":"   Paper workshop  ","start_day":"2031-02-04","end_day":"2031-02-08"
    }))
    .await;
    assert_eq!(original["label"], "Paper workshop");
    let path = format!("{EVENTS}/{}", original["id"]);

    assert_eq!(
        patch(
            &app,
            &path,
            json!({"label":"Changed","start_day":"2031-02-09"}),
            422
        )
        .await,
        json!({"error":{"field":"end_day","code":"invalid_value"}})
    );
    assert_eq!(get(&app, RANGE).await["events"], json!([original]));

    let revised = patch(
        &app,
        &path,
        json!({"label":"Paper folding","start_day":"2031-02-02"}),
        200,
    )
    .await;
    assert_eq!(
        revised,
        json!({"id":original["id"],"kind":"period","label":"Paper folding",
                              "start_day":"2031-02-02","end_day":"2031-02-08"})
    );
    let reopened = patch(&app, &path, json!({"end_day":null}), 200).await;
    assert_eq!(
        reopened,
        json!({"id":original["id"],"kind":"period","label":"Paper folding",
                               "start_day":"2031-02-02","end_day":null})
    );
    assert_eq!(get(&app, RANGE).await["events"], json!([reopened]));

    request(&app, Method::DELETE, &path, Body::empty(), 204).await;
    assert_eq!(get(&app, RANGE).await["events"], json!([]));
    let replacement = create(
        &app,
        json!({"kind":"event","label":"Finished a sketch","start_day":"2031-02-04"}),
    )
    .await;
    assert_ne!(replacement["id"], original["id"]);
    let missing = json!({"error":{"field":"id","code":"not_found"}});
    assert_eq!(
        patch(&app, &path, json!({"label":"Corrected"}), 404).await,
        missing
    );
    assert_eq!(
        request(&app, Method::DELETE, &path, Body::empty(), 404).await,
        missing
    );

    let replacement_path = format!("{EVENTS}/{}", replacement["id"]);
    let corrected = patch(
        &app,
        &replacement_path,
        json!({"start_day":"2031-02-08"}),
        200,
    )
    .await;
    assert_eq!(corrected["start_day"], "2031-02-08");
    assert_eq!(
        patch(
            &app,
            &replacement_path,
            json!({"end_day":"2031-02-08"}),
            422
        )
        .await,
        json!({"error":{"field":"end_day","code":"invalid_value"}})
    );
    assert_eq!(
        patch(&app, &replacement_path, json!({"kind":"period"}), 422).await,
        json!({"error":{"field":"kind","code":"invalid_value"}})
    );
}

#[tokio::test]
async fn rejects_invalid_ids_fields_and_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(open(&dir.path().join("journal.sqlite")).await.unwrap());
    for (body, field) in [
        (json!([]), "body"),
        (json!({"label":"Sketch","start_day":"2031-02-04"}), "kind"),
        (
            json!({"kind":"other","label":"Sketch","start_day":"2031-02-04"}),
            "kind",
        ),
        (
            json!({"kind":"event","label":"  ","start_day":"2031-02-04"}),
            "label",
        ),
        (
            json!({"kind":"event","label":"a\0b","start_day":"2031-02-04"}),
            "label",
        ),
        (
            json!({"kind":"event","label":"é".repeat(201),"start_day":"2031-02-04"}),
            "label",
        ),
        (
            json!({"kind":"period","label":"Sketch","start_day":"2031-02-29"}),
            "start_day",
        ),
        (
            json!({"kind":"period","label":"Sketch","start_day":"2031-2-04"}),
            "start_day",
        ),
        (
            json!({"kind":"period","label":"Sketch","start_day":"0000-02-04"}),
            "start_day",
        ),
        (
            json!({"kind":"period","label":"Sketch","start_day":null}),
            "start_day",
        ),
        (
            json!({"kind":"period","label":"Sketch","start_day":"2031-02-04","end_day":"2031-02-03"}),
            "end_day",
        ),
        (
            json!({"kind":"period","label":"Sketch","start_day":"2031-02-04","end_day":"2031-04-31"}),
            "end_day",
        ),
        (
            json!({"kind":"event","label":"Sketch","start_day":"2031-02-04","end_day":"2031-02-04"}),
            "end_day",
        ),
        (
            json!({"kind":"event","label":"Sketch","start_day":"2031-02-04","id":9}),
            "id",
        ),
    ] {
        assert_eq!(
            request(&app, Method::POST, EVENTS, body.to_string().into(), 422).await,
            json!({"error":{"field":field,"code":"invalid_value"}})
        );
    }
    assert_eq!(
        request(&app, Method::POST, EVENTS, Body::from("{"), 400).await,
        json!({"error":{"field":"body","code":"invalid_request"}})
    );
    for (query, field) in [
        ("", "start"),
        ("?start=2031-02-04", "end"),
        ("?start=2031-02-04&end=2031-02-03", "end"),
        ("?start=2031-02-04&end=2041-03-01", "end"),
        ("?start=2031-02-04&end=2031-02-04&end=2031-02-05", "end"),
        ("?start=2031-02-04&end=2031-02-04&limit=2", "limit"),
    ] {
        assert_eq!(
            request(
                &app,
                Method::GET,
                &format!("{EVENTS}{query}"),
                Body::empty(),
                422
            )
            .await,
            json!({"error":{"field":field,"code":"invalid_value"}})
        );
    }
    for id in ["0", "-1", "abc", "9223372036854775808"] {
        assert_eq!(
            request(
                &app,
                Method::DELETE,
                &format!("{EVENTS}/{id}"),
                Body::empty(),
                422
            )
            .await,
            json!({"error":{"field":"id","code":"invalid_value"}})
        );
    }
    assert_eq!(get(&app, RANGE).await["events"], json!([]));
    let max_label = "é".repeat(200);
    assert_eq!(
        create(
            &app,
            json!({"kind":"event","label":max_label,"start_day":"2032-02-29"})
        )
        .await["label"],
        max_label
    );
}

#[tokio::test]
async fn upgrades_version_four_and_restores_backups_before_and_after_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("journal.sqlite");
    let backup_v4 = dir.path().join("previous.sqlite");
    let current_backup = dir.path().join("current.sqlite");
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
    ] {
        sqlx::raw_sql(migration).execute(&old).await.unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO days(day,note,happiness) VALUES('2031-02-04','Example note',7);
         INSERT INTO habits(id,name,start_day) VALUES(1,'Example habit','2031-02-01');
         INSERT INTO habit_outcomes VALUES(1,'2031-02-04','completed');
         INSERT INTO measurements(day,metric,amount,unit,source,complete,state)
         VALUES('2031-02-04','steps',0,'steps','manual',1,'current');",
    )
    .execute(&old)
    .await
    .unwrap();
    old.close().await;
    std::fs::copy(&file, &backup_v4).unwrap();

    let pool = open(&file).await.unwrap();
    let app = router(pool.clone());
    let original_day = get(&app, DAY).await;
    let original_analytics = get(&app, ANALYTICS).await;
    assert_eq!(original_day["note"], "Example note");
    assert_eq!(original_day["happiness"], 7);
    assert_eq!(original_day["steps"]["total"], 0);
    let event_day = original_analytics["days"]
        .as_array()
        .unwrap()
        .iter()
        .find(|day| day["day"] == "2031-02-04")
        .unwrap();
    assert_eq!(event_day["happiness"], 7);
    assert_eq!(event_day["steps"], json!({"value":0}));
    assert_eq!(event_day["checked"], json!([1]));
    assert_eq!(get(&app, RANGE).await["events"], json!([]));
    let event = create(
        &app,
        json!({"kind":"event","label":"First swatch","start_day":"2031-02-04"}),
    )
    .await;
    pool.close().await;
    std::fs::copy(&file, &current_backup).unwrap();

    let pool = open(&file).await.unwrap();
    let app = router(pool.clone());
    assert_eq!(get(&app, RANGE).await["events"], json!([event]));
    let path = format!("{EVENTS}/{}", event["id"]);
    request(&app, Method::DELETE, &path, Body::empty(), 204).await;
    pool.close().await;

    for (backup, expected) in [(backup_v4, json!([])), (current_backup, json!([event]))] {
        std::fs::copy(backup, &file).unwrap();
        let pool = open(&file).await.unwrap();
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(version, 7);
        let app = router(pool.clone());
        assert_eq!(get(&app, DAY).await, original_day);
        assert_eq!(get(&app, ANALYTICS).await, original_analytics);
        assert_eq!(get(&app, RANGE).await["events"], expected);
        pool.close().await;
    }
}
