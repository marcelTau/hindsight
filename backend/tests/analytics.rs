use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request},
};
use hindsight::{open, router};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn request(app: &Router, path: &str, data: Option<Value>, status: u16) -> Value {
    let request = Request::builder()
        .method(if data.is_some() {
            Method::PATCH
        } else {
            Method::GET
        })
        .uri(path)
        .header("content-type", "application/json")
        .body(data.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), status, "{path}");
    serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap()).unwrap()
}

#[tokio::test]
async fn validates_inclusive_date_bounds_and_parameters() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(open(&dir.path().join("test.sqlite")).await.unwrap());

    for (query, field) in [
        ("", "start"),
        ("?start=2024-02-29", "end"),
        ("?end=2024-02-29", "start"),
        ("?start=2024-02-29&end=2024-02-28", "end"),
        ("?start=2024-01-01&end=2034-01-08", "end"),
        ("?start=2023-02-29&end=2024-02-29", "start"),
        ("?start=2024-02-29&end=2024-04-31", "end"),
        ("?start=2024-2-29&end=2024-02-29", "start"),
        ("?start=0000-01-01&end=2024-02-29", "start"),
        ("?start=2024-02-29&end=%XX", "end"),
        ("?start=&end=2024-02-29", "start"),
        ("?start=2024-02-29&end", "query"),
        ("?start=2024-02-29&&end=2024-02-29", "query"),
        ("?start=2024-02-29&end=2024-02-29&other=1", "other"),
        (
            "?start=2024-02-29&end=2024-02-29&%73tart=2024-02-29",
            "start",
        ),
        ("?start=2024-02-29&end=2024-02-29&end=2024-02-29", "end"),
    ] {
        let response = request(&app, &format!("/api/v1/analytics{query}"), None, 422).await;
        assert_eq!(
            response,
            json!({"error":{"field":field,"code":"invalid_value"}})
        );
    }

    for (start, end, size) in [
        ("0001-01-01", "0001-01-01", 1),
        ("2024-01-01", "2034-01-07", 3660),
        ("9999-12-31", "9999-12-31", 1),
    ] {
        let path = format!("/api/v1/analytics?end={end}&start={start}");
        let response = request(&app, &path, None, 200).await;
        assert_eq!(response["start"], start);
        assert_eq!(response["end"], end);
        assert_eq!(response["habits"], json!([]));
        let days = response["days"].as_array().unwrap();
        assert_eq!(days.len(), size);
        assert_eq!(days[0]["day"], start);
        assert_eq!(days[size - 1]["day"], end);
        assert!(
            days.windows(2)
                .all(|pair| pair[0]["day"].as_str() < pair[1]["day"].as_str())
        );
    }
}

#[tokio::test]
async fn returns_only_current_values_and_active_checks_for_every_day() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let app = router(pool.clone());
    sqlx::raw_sql(
        "INSERT INTO days(day, happiness, note) VALUES
            ('2024-02-27', 3, 'Outside the range'),
            ('2024-02-28', NULL, 'A fictional note'),
            ('2024-02-29', 8, 'A second fictional note');

         INSERT INTO habits(id, name, start_day, end_day) VALUES
            (1, 'Origami', '2024-01-01', '2024-02-27'),
            (2, 'Paper craft', '2024-01-01', '2024-02-28'),
            (3, 'Sketch', '2024-02-29', NULL),
            (4, 'Read', '2024-02-25', '2024-02-29'),
            (5, 'Knit', '2024-03-02', NULL),
            (6, 'Practice scales', '2024-03-01', NULL);

         INSERT INTO habit_outcomes(habit_id, day, outcome) VALUES
            (1, '2024-02-27', 'completed'),
            (2, '2024-02-28', 'completed'),
            (2, '2024-02-29', 'completed'),
            (3, '2024-02-28', 'completed'),
            (3, '2024-02-29', 'completed'),
            (4, '2024-02-28', 'skipped'),
            (4, '2024-02-29', 'completed'),
            (5, '2024-03-02', 'completed');

         INSERT INTO measurements(day, metric, amount, unit, source, observed_at, complete, state) VALUES
            ('2024-02-27', 'steps', 300, 'steps', 'counter', NULL, 1, 'current'),
            ('2024-02-28', 'steps', 125, 'steps', 'counter', NULL, 0, 'current'),
            ('2024-02-29', 'steps', 0, 'steps', 'counter', NULL, 1, 'current'),
            ('2024-02-29', 'steps', 80, 'steps', 'counter', NULL, 0, 'pending'),
            ('2024-02-29', 'energy', 430125, 'kcal', 'log', NULL, 0, 'current'),
            ('2024-02-29', 'energy', 700000, 'kcal', 'log', NULL, 1, 'retired'),
            ('2024-02-29', 'weight', 67300, 'kg', 'scale', '2024-02-29T08:30:00+00:00', 1, 'current'),
            ('2024-02-29', 'weight', 145250, 'lb', 'scale', '2024-02-29T09:00:00+02:00', 1, 'current'),
            ('2024-02-29', 'weight', 66000, 'kg', 'scale', '2024-02-29T07:00:00+00:00', 1, 'current'),
            ('2024-02-29', 'weight', 66900, 'kg', 'manual', NULL, 1, 'current'),
            ('2024-02-29', 'weight', 66200, 'kg', 'scale', '2024-02-29T06:00:00+00:00', 1, 'pending'),
            ('2024-02-29', 'weight', 66500, 'kg', 'scale', '2024-02-29T06:30:00+00:00', 1, 'retired'),
            ('2024-03-01', 'steps', 410, 'steps', 'counter', NULL, 0, 'current'),
            ('2024-03-01', 'energy', 600000, 'kcal', 'log', NULL, 1, 'current');",
    )
    .execute(&pool)
    .await
    .unwrap();
    request(
        &app,
        "/api/v1/days/2024-03-01",
        Some(json!({"steps":null})),
        200,
    )
    .await;
    request(
        &app,
        "/api/v1/days/2024-03-01/measurements",
        Some(json!({"action":"set","metric":"energy","value":null,"complete":false})),
        200,
    )
    .await;

    let actual = request(
        &app,
        "/api/v1/analytics?start=2024-02-28&end=2024-03-01",
        None,
        200,
    )
    .await;
    assert_eq!(
        actual,
        json!({
            "start":"2024-02-28", "end":"2024-03-01",
            "habits":[
                {"id":2,"name":"Paper craft","start_day":"2024-01-01","end_day":"2024-02-28"},
                {"id":3,"name":"Sketch","start_day":"2024-02-29","end_day":null},
                {"id":4,"name":"Read","start_day":"2024-02-25","end_day":"2024-02-29"},
                {"id":6,"name":"Practice scales","start_day":"2024-03-01","end_day":null}
            ],
            "days":[
                {"day":"2024-02-28","happiness":null,"steps":{"value":125,"complete":false},
                 "protein":null,"caffeine":null,"energy":null,"weights":[],"checked":[2]},
                {"day":"2024-02-29","happiness":8,"steps":{"value":0,"complete":true},
                 "protein":null,"caffeine":null,"energy":{"value":430.125,"complete":false},"weights":[
                     {"value":66.9,"unit":"kg"},{"value":145.25,"unit":"lb"},
                     {"value":66.0,"unit":"kg"},{"value":67.3,"unit":"kg"}
                 ],"checked":[3,4]},
                {"day":"2024-03-01","happiness":null,"steps":null,"protein":null,"caffeine":null,"energy":null,"weights":[],"checked":[]}
            ]
        })
    );
}
