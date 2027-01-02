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
    send(
        app,
        if body.is_some() { "PATCH" } else { "GET" },
        path,
        body.unwrap_or_default(),
        status,
    )
    .await
}

async fn send(app: &Router, method: &str, path: &str, body: &str, status: u16) -> Value {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_owned()))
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
async fn validate_before_writing_and_preserve_imported_readings() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    let blank = json!({"day":"2026-03-23","tags":[],"reflections":[],"note":null,"happiness":null,"steps":null});
    assert_eq!(get(&app, DAY).await, blank);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM days")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    hindsight::measurements::import(
        &pool,
        &[hindsight::measurements::Sample {
            metric: "steps",
            unit: "steps",
            value: 123.,
            source: "test",
            observed_at: "2026-03-23T00:00:00+00:00",
        }],
    )
    .await
    .unwrap();
    let before = patch(&app, DAY, json!({"happiness":10})).await;
    assert_eq!(before["steps"]["total"], 123);
    assert_eq!(get(&app, WEEK).await["days"][0]["steps"], 123);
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
            json!({"total":123,"source":"manual","unit":"steps","observed_at":null})
        );
    }
    assert_eq!(get(&app, WEEK).await["below"]["count"], 1);
    assert_eq!(
        patch(&app, DAY, json!({"steps":null,"note":" ","happiness":null})).await,
        blank
    );
}

const HABITS: &str = "/api/v1/habits";
const FIRST: &str = "/api/v1/habits/1";
const LIST: &str = "/api/v1/days/2026-03-23/habits";
const DONE: &str = r#"{"outcome":"completed"}"#;
const CLEAR: &str = r#"{"outcome":null}"#;

async fn create(app: &Router, name: &str) -> Value {
    let body = json!({"name":name,"start_day":"2026-03-23"});
    send(app, "POST", HABITS, &body.to_string(), 200).await
}

#[tokio::test]
async fn migrate_populated_journal_and_restore_archived_history() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.sqlite");
    let backup = dir.path().join("copy.sqlite");
    let old = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&file)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/001_init.sql"))
        .execute(&old)
        .await
        .unwrap();
    sqlx::raw_sql("INSERT INTO days(day,note,happiness) VALUES('2026-03-23','Puzzle',4); INSERT INTO steps(day,total,source,complete) VALUES('2026-03-23',0,'manual',1)").execute(&old).await.unwrap();
    let before = json!({"day":"2026-03-23","note":"Puzzle","happiness":4,"steps":{"total":0,"unit":"steps","source":"manual","observed_at":null},"tags":[],"reflections":[]});
    old.close().await;

    let pool = open(&file).await.unwrap();
    let app = router(pool.clone());
    assert_eq!(
        get(&app, LIST).await,
        json!({"day":"2026-03-23","habits":[]})
    );
    assert_eq!(
        create(&app, " Crane ").await,
        json!({"id":1,"name":"Crane","start_day":"2026-03-23","end_day":null})
    );
    assert_eq!(create(&app, "Boat").await["id"], 2);
    let first = format!("{LIST}/1");
    let second = format!("{LIST}/2");
    let next = LIST.replace("-23", "-24");
    send(&app, "PUT", &second, DONE, 200).await;
    send(&app, "PUT", &format!("{next}/1"), DONE, 200).await;
    for _ in 0..2 {
        let saved = send(&app, "PUT", &first, DONE, 200).await;
        assert_eq!(saved["habits"][0]["outcome"], "completed");
        assert_eq!(saved["habits"].as_array().unwrap().len(), 2);
    }
    send(&app, "PUT", &first, r#"{"outcome":"skipped"}"#, 200).await;
    patch(&app, FIRST, json!({"name":"Origami"})).await;
    send(&app, "PATCH", FIRST, r#"{"end_day":"2026-03-23"}"#, 409).await;
    patch(&app, FIRST, json!({"end_day":"2026-03-24"})).await;
    let history = get(&app, LIST).await;
    assert_eq!(
        history["habits"][0],
        json!({
            "id":1,"name":"Origami","start_day":"2026-03-23","end_day":"2026-03-24",
            "active":true,"outcome":"skipped"
        })
    );
    assert_eq!(get(&app, DAY).await, before);
    pool.close().await;
    std::fs::copy(&file, &backup).unwrap();

    let pool = open(&file).await.unwrap();
    let app = router(pool.clone());
    assert_eq!(get(&app, LIST).await, history);
    let cleared = send(&app, "PUT", &first, CLEAR, 200).await;
    assert_eq!(cleared["habits"][0]["outcome"], Value::Null);
    assert_eq!(cleared["habits"][1]["outcome"], "completed");
    assert_eq!(get(&app, &next).await["habits"][0]["outcome"], "completed");
    assert_eq!(get(&app, DAY).await, before);
    pool.close().await;
    std::fs::copy(&backup, &file).unwrap();
    let app = router(open(&file).await.unwrap());
    assert_eq!(get(&app, LIST).await, history);
    assert_eq!(get(&app, DAY).await, before);
}

#[tokio::test]
async fn extend_habit_across_weeks_without_losing_checks_or_changing_archive() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(open(&dir.path().join("test.sqlite")).await.unwrap());
    create(&app, "Boat").await;
    let sunday = "/api/v1/days/2026-03-22/habits/1";
    send(&app, "PUT", &format!("{LIST}/1"), DONE, 200).await;
    send(&app, "PUT", sunday, DONE, 422).await;
    patch(&app, FIRST, json!({"end_day":"2026-03-24"})).await;
    let saved = patch(&app, FIRST, json!({"start_day":"2026-03-22"})).await;
    assert_eq!(saved["end_day"], "2026-03-24");
    send(&app, "PUT", sunday, DONE, 200).await;
    let range = "/api/v1/analytics?start=2026-03-21&end=2026-03-22";
    let trends = get(&app, range).await;
    assert_eq!(trends["habits"][0]["start_day"], "2026-03-22");
    assert_eq!(trends["days"][1]["checked"], json!([1]));
    for start in ["2026-03-23", "2026-02-29", ""] {
        let body = json!({"name":"Changed","start_day":start});
        send(&app, "PATCH", FIRST, &body.to_string(), 422).await;
    }
    for day in ["22", "23"] {
        let list = get(&app, &LIST.replace("-23", &format!("-{day}"))).await;
        let habit = &list["habits"][0];
        assert_eq!(habit["name"], "Boat");
        assert_eq!(habit["outcome"], "completed");
        assert_eq!(habit["start_day"], "2026-03-22");
    }
}

#[tokio::test]
async fn validate_habits_and_distinguish_inactive_dates() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(open(&dir.path().join("test.sqlite")).await.unwrap());
    assert_eq!(get(&app, LIST).await["habits"], json!([]));
    send(&app, "POST", HABITS, "{", 400).await;
    send(
        &app,
        "POST",
        HABITS,
        r#"{"name":" ","start_day":"2026-03-23"}"#,
        422,
    )
    .await;
    send(
        &app,
        "POST",
        HABITS,
        r#"{"name":"Boat","start_day":"2026-02-29"}"#,
        422,
    )
    .await;
    create(&app, "Boat").await;
    send(
        &app,
        "PATCH",
        FIRST,
        r#"{"name":"Crane","end_day":"2026-03-22"}"#,
        422,
    )
    .await;
    patch(&app, FIRST, json!({"end_day":"2026-03-23"})).await;
    let before = get(&app, LIST).await;
    assert_eq!(before["habits"][0]["name"], "Boat");
    assert_eq!(before["habits"][0]["active"], true);
    assert_eq!(before["habits"][0]["outcome"], Value::Null);
    send(&app, "PATCH", FIRST, r#"{"end_day":"2026-03-24"}"#, 409).await;
    for day in ["-22", "-24"] {
        let path = LIST.replace("-23", day);
        assert_eq!(get(&app, &path).await["habits"][0]["active"], false);
        send(&app, "PUT", &format!("{path}/1"), DONE, 422).await;
    }
    send(&app, "PUT", &format!("{LIST}/99"), DONE, 404).await;
    for body in [
        "{}",
        r#"{"outcome":0}"#,
        r#"{"outcome":"done"}"#,
        r#"{"outcome":"completed","other":1}"#,
    ] {
        send(&app, "PUT", &format!("{LIST}/1"), body, 422).await;
    }
    assert_eq!(get(&app, LIST).await, before);
}

#[tokio::test]
async fn weekly_grid_includes_only_overlapping_habits_and_checked_dates() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(open(&dir.path().join("test.sqlite")).await.unwrap());
    let week = "/api/v1/habits?start=2026-03-23";
    assert_eq!(get(&app, week).await["habits"], json!([]));
    create(&app, "Crane").await;
    create(&app, "Boat").await;
    send(
        &app,
        "POST",
        HABITS,
        r#"{"name":"Kite","start_day":"2026-03-30"}"#,
        200,
    )
    .await;
    send(&app, "PUT", &format!("{LIST}/1"), DONE, 200).await;
    send(&app, "PUT", "/api/v1/days/2026-03-24/habits/1", DONE, 200).await;
    patch(&app, FIRST, json!({"end_day":"2026-03-24"})).await;
    send(
        &app,
        "PUT",
        "/api/v1/days/2026-03-29/habits/2",
        r#"{"outcome":"skipped"}"#,
        200,
    )
    .await;
    send(&app, "PUT", "/api/v1/days/2026-03-30/habits/2", DONE, 200).await;
    let grid = get(&app, week).await;
    assert_eq!(
        grid["habits"],
        json!([
            {"id":1,"name":"Crane","start_day":"2026-03-23","end_day":"2026-03-24","checked":["2026-03-23","2026-03-24"]},
            {"id":2,"name":"Boat","start_day":"2026-03-23","end_day":null,"checked":[]}
        ])
    );
    send(&app, "PUT", &format!("{LIST}/1"), CLEAR, 200).await;
    assert_eq!(
        get(&app, week).await["habits"][0]["checked"],
        json!(["2026-03-24"])
    );
    let next = get(&app, &week.replace("-23", "-30")).await;
    assert_eq!(next["habits"][0]["checked"], json!(["2026-03-30"]));
    assert_eq!(next["habits"][1]["name"], "Kite");
    request(&app, HABITS, None, 422).await;
    request(&app, "/api/v1/habits?start=9999-12-26", None, 422).await;
}

#[tokio::test]
async fn compare_checked_and_unchecked_rated_days_in_active_period() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(open(&dir.path().join("test.sqlite")).await.unwrap());
    let url = "/api/v1/comparisons/habits/1?start=2026-03-23";
    request(&app, url, None, 404).await;
    create(&app, "Fold a crane").await;
    create(&app, "Draw a circle").await;
    let empty = get(&app, url).await;
    let no_scores = json!({"count":0,"dates":[],"mean":null});
    assert_eq!(empty["unchecked"], no_scores);
    assert_eq!(empty["completed"], no_scores);
    assert_eq!(empty["excluded"]["count"], 7);

    for (n, score, outcome) in [
        (23, Some(8), Some("completed")),
        (24, Some(6), Some("completed")),
        (25, Some(4), Some("skipped")),
        (26, Some(6), Some("skipped")),
        (27, Some(9), None),
        (28, None, Some("completed")),
    ] {
        let path = format!("/api/v1/days/2026-03-{n}");
        patch(&app, &path, json!({"happiness":score})).await;
        if let Some(mark) = outcome {
            let edit = json!({"outcome":mark});
            send(
                &app,
                "PUT",
                &format!("{path}/habits/1"),
                &edit.to_string(),
                200,
            )
            .await;
        }
    }
    // A mark on the same day for a different habit cannot fill this gap.
    send(&app, "PUT", "/api/v1/days/2026-03-27/habits/2", DONE, 200).await;
    let week = get(&app, url).await;
    assert_eq!(week["habit_id"], 1);
    assert_eq!(
        week["completed"],
        json!({"count":2,"dates":["2026-03-23","2026-03-24"],"mean":7.0})
    );
    assert_eq!(
        week["unchecked"],
        json!({"count":3,"dates":["2026-03-25","2026-03-26","2026-03-27"],"mean":6.3})
    );
    assert_eq!(
        week["excluded"],
        json!({"count":2,"dates":["2026-03-28","2026-03-29"]})
    );
    assert_eq!(week["outside"]["count"], 0);
    assert_eq!(week["days"][4]["reason"], Value::Null);
    assert_eq!(week["days"][5]["reason"], "missing_rating");
    assert_eq!(week["days"][6]["reason"], "missing_rating");
    assert_eq!(
        week["days"][2],
        json!({"day":"2026-03-25","checked":false,"happiness":4,"reason":null})
    );

    patch(&app, FIRST, json!({"end_day":"2026-03-28"})).await;
    patch(&app, "/api/v1/days/2026-03-25", json!({"happiness":8})).await;
    let updated = get(&app, url).await;
    assert_eq!(updated["unchecked"]["mean"], 7.7);
    assert_eq!(updated["unchecked"]["dates"], week["unchecked"]["dates"]);
    assert_eq!(
        updated["outside"],
        json!({"count":1,"dates":["2026-03-29"]})
    );
    assert_eq!(updated["days"][6]["reason"], "outside_period");
    assert_eq!(updated["excluded"]["count"], 1);
    let earlier = get(&app, &url.replace("-23", "-21")).await;
    assert_eq!(earlier["outside"]["count"], 2);
    assert_eq!(earlier["completed"], week["completed"]);
    for start in [
        "",
        "2026-02-29",
        "9999-12-26",
        "2026-03-23&start=2026-03-23",
    ] {
        request(&app, &url.replace("2026-03-23", start), None, 422).await;
    }
}

#[tokio::test]
async fn writing_is_optional_atomic_and_keeps_each_question_version() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.sqlite");
    let pool = open(&file).await.unwrap();
    let app = router(pool.clone());
    let questions = "/api/v1/questions";
    send(&app, "POST", questions, r#"{"wording":"  "}"#, 422).await;
    let id = send(&app, "POST", questions, r#"{"wording":"First?"}"#, 200).await["id"].clone();
    let history = format!("{questions}/{id}");
    let later = DAY.replace("-23", "-24");
    let first = json!({"id":id,"wording":"First?","answer":"A"});
    let solo = patch(&app, &later, json!({"reflections":[first]})).await;
    assert_eq!(solo["note"], Value::Null);
    assert_eq!(solo["happiness"], Value::Null);
    patch(&app, &history, json!({"wording":"Next?"})).await;
    let second = json!({"id":id,"wording":"Next?","answer":"B"});
    let starter = json!({"id":1,"wording":"What surprised you?","answer":"C"});
    let saved = patch(
        &app,
        DAY,
        json!({"reflections":[second,starter],"tags":[" Blue ","Red"]}),
    )
    .await;
    assert_eq!(saved["tags"], json!(["Blue", "Red"]));
    assert_eq!(saved["reflections"], json!([starter, second]));
    for bad in [
        json!({"tags":["blue"," Blue"]}),
        json!({"tags":[" "]}),
        json!({"tags":["Orange"],"reflections":[first]}),
        json!({"reflections":[second,second]}),
        json!({"reflections":[{"id":id,"wording":"Next?","answer":" "}]}),
    ] {
        let mut bad = bad;
        bad["note"] = json!("Rollback");
        request(&app, DAY, Some(&bad.to_string()), 422).await;
        assert_eq!(get(&app, DAY).await, saved);
    }
    patch(&app, &history, json!({"archived":true})).await;
    patch(
        &app,
        &later,
        json!({"reflections":[{"id":id,"wording":"First?","answer":"Edited"}]}),
    )
    .await;
    let cleared = patch(
        &app,
        DAY,
        json!({"tags":[],"reflections":[{"id":1,"answer":null}]}),
    )
    .await;
    assert_eq!(cleared["reflections"], json!([second]));
    pool.close().await;
    let app = router(open(&file).await.unwrap());
    assert_eq!(get(&app, DAY).await["tags"], json!([]));
    let choices = get(&app, "/api/v1/writing").await;
    assert_eq!(choices["tags"], json!(["Blue", "Red"]));
    assert_eq!(choices["questions"][2]["archived"], true);
    assert_eq!(
        get(&app, &history).await,
        json!([
            {"day":"2026-03-23","wording":"Next?","answer":"B"},
            {"day":"2026-03-24","wording":"First?","answer":"Edited"}
        ])
    );
}

#[tokio::test]
async fn one_habit_order_survives_reopen_and_date_filters() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("order.sqlite");
    let pool = open(&file).await.unwrap();
    let app = router(pool.clone());
    let endpoint = "/api/v1/habits/order";
    for name in ["Alpha", "Bravo", "Charlie"] {
        create(&app, name).await;
    }
    send(&app, "PUT", "/api/v1/days/2026-03-23/habits/3", DONE, 200).await;
    send(&app, "PATCH", FIRST, r#"{"end_day":"2026-03-25"}"#, 200).await;
    for bad in [
        r#"{"id":3}"#,
        r#"{"id":3,"after":3}"#,
        r#"{"id":3,"after":999}"#,
    ] {
        send(&app, "PUT", endpoint, bad, 422).await;
    }
    let moved = send(&app, "PUT", endpoint, r#"{"id":3,"after":null}"#, 200).await;
    assert_eq!(moved["ids"], json!([3, 1, 2]));
    pool.close().await;
    let app = router(open(&file).await.unwrap());
    create(&app, "Delta").await;
    for path in [
        LIST,
        "/api/v1/habits?start=2026-03-23",
        "/api/v1/analytics?start=2026-03-23&end=2026-03-31",
    ] {
        let body = get(&app, path).await;
        let ids: Vec<_> = body["habits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, [3, 1, 2, 4]);
    }
    assert_eq!(get(&app, LIST).await["habits"][0]["outcome"], "completed");
    let later = get(&app, "/api/v1/habits?start=2026-04-06").await;
    assert_eq!(later["habits"].as_array().unwrap().len(), 3);
    assert_eq!(later["habits"][0]["id"], 3);
    let moved = send(&app, "PUT", endpoint, r#"{"id":2,"after":4}"#, 200).await;
    assert_eq!(moved["ids"], json!([3, 1, 4, 2]));
}
