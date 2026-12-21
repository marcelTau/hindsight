use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use hindsight::{open, router};
use serde_json::{Value, json};
use tower::ServiceExt;

const WEEK: &str = "/api/v1/comparisons/steps?start=2026-03-23&threshold=5000";
const DAY: &str = "/api/v1/days/2026-03-23";

async fn request(app: &Router, path: &str, body: Option<&str>, status: u16) -> Value {
    let req = Request::builder()
        .method(if body.is_some() { "PATCH" } else { "GET" })
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.unwrap_or_default().to_owned()))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()["content-type"], "application/json");
    serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap()
}
async fn get(app: &Router, path: &str) -> Value {
    request(app, path, None, 200).await
}
async fn patch(app: &Router, path: &str, body: Value) -> Value {
    request(app, path, Some(&body.to_string()), 200).await
}

#[tokio::test]
async fn compare_edit_reopen_and_restore() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.sqlite");
    let backup = dir.path().join("copy.sqlite");
    let pool = open(&file).await.unwrap();
    let app = router(pool.clone());
    let empty = get(&app, WEEK).await;
    assert_eq!(empty["excluded"]["count"], 7);
    assert_eq!(empty["below"], json!({"count":0,"mean":null,"dates":[]}));
    for (date, steps, score) in [
        (23, Some(6000), Some(8)),
        (24, Some(5000), Some(6)),
        (25, Some(0), Some(4)),
        (26, Some(2000), Some(6)),
        (27, None, Some(9)),
        (28, Some(7000), None),
    ] {
        patch(
            &app,
            &format!("/api/v1/days/2026-03-{date}"),
            json!({"happiness":score,"steps":steps}),
        )
        .await;
    }
    let week = get(&app, WEEK).await;
    assert_eq!(
        week["at_or_above"],
        json!({"count":2,"mean":7.0,"dates":["2026-03-23","2026-03-24"]})
    );
    assert_eq!(
        week["below"],
        json!({"count":2,"mean":5.0,"dates":["2026-03-25","2026-03-26"]})
    );
    assert_eq!(
        week["excluded"],
        json!({"count":3,"dates":["2026-03-27","2026-03-28","2026-03-29"]})
    );
    assert_eq!(week["days"].as_array().unwrap().len(), 7);
    assert_eq!(week["days"][2]["steps"], 0);
    let high = get(&app, &WEEK.replace("5000", "8000")).await;
    assert_eq!(high["at_or_above"], empty["below"]);
    assert_eq!(high["below"]["mean"], 6.0);
    patch(&app, DAY, json!({"note":"  Puzzle  "})).await;
    assert_eq!(get(&app, DAY).await["note"], "Puzzle");
    assert_eq!(get(&app, WEEK).await, week);
    pool.close().await;
    std::fs::copy(&file, &backup).unwrap();

    let pool = open(&file).await.unwrap();
    let app = router(pool.clone());
    let edit = patch(&app, "/api/v1/days/2026-03-25", json!({"happiness":8})).await;
    assert_eq!(edit["steps"]["total"], 0);
    assert_eq!(get(&app, WEEK).await["below"]["mean"], 7.0);
    pool.close().await;
    let pool = open(&file).await.unwrap();
    assert_eq!(get(&router(pool.clone()), WEEK).await["below"]["mean"], 7.0);
    pool.close().await;
    std::fs::copy(&backup, &file).unwrap();
    assert_eq!(get(&router(open(&file).await.unwrap()), WEEK).await, week);
}

#[tokio::test]
async fn validate_before_writing_and_preserve_partial_readings() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    let blank = json!({"day":"2026-03-23","note":null,"happiness":null,"steps":null});
    assert_eq!(get(&app, DAY).await, blank);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM days")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    sqlx::query("INSERT INTO steps(day,total,source,complete) VALUES('2026-03-23',123,'test',0)")
        .execute(&pool)
        .await
        .unwrap();
    let before = patch(&app, DAY, json!({"happiness":10})).await;
    assert_eq!(before["steps"]["total"], 123);
    assert_eq!(get(&app, WEEK).await["days"][0]["steps"], Value::Null);
    for (body, field) in [
        (
            json!({"happiness":11,"note":"changed","steps":5}),
            "happiness",
        ),
        (json!({"happiness":0}), "happiness"),
        (json!({"happiness":1.5}), "happiness"),
        (json!({"steps":"3"}), "steps"),
        (json!({"steps":2147483648_i64}), "steps"),
        (json!({"other":null}), "other"),
    ] {
        assert_eq!(
            request(&app, DAY, Some(&body.to_string()), 422).await,
            json!({"error":{"field":field,"code":"invalid_value"}})
        );
    }
    request(&app, DAY, Some("{"), 400).await;
    request(&app, DAY, Some("{}"), 422).await;
    request(&app, "/api/v1/days/2026-02-29", None, 422).await;
    request(&app, &WEEK.replace("5000", "-1"), None, 422).await;
    request(&app, "/api/v1/comparisons/steps?threshold=0", None, 422).await;
    assert_eq!(get(&app, DAY).await, before);
    for _ in 0..2 {
        let saved = patch(&app, DAY, json!({"steps":123})).await;
        assert_eq!(
            saved["steps"],
            json!({"total":123,"source":"manual","unit":"steps","complete":true,"observed_at":null})
        );
    }
    assert_eq!(get(&app, WEEK).await["below"]["count"], 1);
    assert_eq!(
        patch(&app, DAY, json!({"steps":null,"note":" ","happiness":null})).await,
        blank
    );
}
