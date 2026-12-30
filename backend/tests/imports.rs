use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use hindsight::{imports, open, router};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};
use tower::ServiceExt;

const PATH: &str = "/imports/v1/health";
const VIEW: &str = "/api/v1/days/2030-04-03/measurements";
const DAY: &str = "/api/v1/days/2030-04-03";

fn profiles() -> Value {
    json!([
        {"token":"a".repeat(64),"steps":{"name":"Counter","alias":"steps","allow_missing":true},
            "energy":{"name":"Food log","alias":"log"}},
        {"token":"b".repeat(64),"weight":{"name":"Scale","alias":"scale"}}
    ])
}

fn daily() -> Value {
    json!({"data":{"metrics":[
        {"name":"step_count","units":"count","data":[{"date":"2030-04-03 00:00:00 +0200","qty":0}]},
        {"name":"dietary_energy","units":"kcal","data":[{"date":"2030-04-03 00:00:00 +0200","qty":800,"source":"Food log"}]}
    ]}})
}

fn weights() -> Value {
    json!({"data":{"metrics":[
        {"name":"weight","units":"kg","data":[
            {"date":"2030-04-03 00:05:00 +0200","qty":61.125,"source":"Scale"},
            {"date":"2030-04-03 18:02:00 +0200","qty":61.5,"source":"Scale"}]}
    ]}})
}

fn post(tag: &str) -> axum::http::request::Builder {
    Request::post(PATH)
        .header("Authorization", format!("Bearer {}", tag.repeat(64)))
        .header("Content-Type", "application/json")
}

async fn check(app: &Router, req: axum::http::request::Builder, body: String, status: u16) {
    let res = app
        .clone()
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), status);
    assert!(to_bytes(res.into_body(), 1024).await.unwrap().is_empty());
}

async fn read(app: &Router, path: &str) -> Value {
    let res = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    serde_json::from_slice(&to_bytes(res.into_body(), 16384).await.unwrap()).unwrap()
}

async fn setup() -> (tempfile::TempDir, Router, Router) {
    configured(profiles()).await
}

async fn configured(settings: Value) -> (tempfile::TempDir, Router, Router) {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let config = dir.path().join("config");
    fs::write(&config, settings.to_string()).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let receiver = imports::router(pool.clone(), &config).unwrap();
    (dir, receiver, router(pool))
}

#[tokio::test]
async fn default_range_preserves_manual_totals_and_requires_consecutive_days() {
    let (_dir, receiver, journal) = setup().await;
    let previous = "/api/v1/days/2024-10-27/measurements";
    let edit = Request::patch(previous)
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"action":"set","metric":"energy","value":800,"complete":false}).to_string(),
        ))
        .unwrap();
    assert_eq!(journal.clone().oneshot(edit).await.unwrap().status(), 200);
    let mut body = daily();
    for group in body["data"]["metrics"].as_array_mut().unwrap() {
        group["data"][0]["date"] = json!("2024-10-27 00:00:00 +0100");
    }
    let upload = || post("a").header("X-Hindsight-Range", "default-daily");
    body["data"]["metrics"][0]["data"]
        .as_array_mut()
        .unwrap()
        .push(json!({"date":"2024-10-29 00:00:00 +0000","qty":1}));
    check(&receiver, upload(), body.to_string(), 204).await;
    assert_eq!(read(&journal, previous).await["steps"]["complete"], false);
    body["data"]["metrics"][0]["data"][1]["date"] = json!("2024-10-28 00:00:00 +0000");
    check(
        &receiver,
        upload().header("X-Hindsight-Range", "other"),
        body.to_string(),
        204,
    )
    .await;
    assert_eq!(read(&journal, previous).await["steps"]["complete"], false);
    check(&receiver, upload(), body.to_string(), 204).await;
    let saved = read(&journal, previous).await;
    assert_eq!(saved["steps"]["complete"], true);
    assert_eq!(saved["energy"]["source"], "manual");
    assert_eq!(saved["energy"]["complete"], false);
}

#[tokio::test]
async fn full_day_export_completes_only_matching_totals_in_the_same_batch() {
    let mut settings = profiles();
    for metric in ["protein", "caffeine"] {
        settings[0][metric] = json!({"name":"Food log","alias":"log"});
    }
    let (_dir, receiver, journal) = configured(settings).await;
    let previous = "/api/v1/days/2024-03-31/measurements";
    let today = "/api/v1/days/2024-04-01/measurements";
    let upload = || post("a").header("X-Hindsight-Range", "default-daily");
    let mut body = daily();
    let metrics = body["data"]["metrics"].as_array_mut().unwrap();
    for (name, unit) in [("protein", "g"), ("caffeine", "mg")] {
        let mut group = metrics[1].clone();
        group["name"] = json!(name);
        group["units"] = json!(unit);
        metrics.push(group);
    }
    for group in metrics {
        group["data"][0]["date"] = json!("2024-03-31 00:00:00 +0000");
    }
    check(&receiver, upload(), body.to_string(), 204).await;
    let before = read(&journal, previous).await;
    assert_eq!(before["steps"]["complete"], false);
    body["data"]["metrics"][0]["data"]
        .as_array_mut()
        .unwrap()
        .push(json!({"date":"2024-04-01 00:00:00 +0100","qty":7}));
    check(&receiver, post("a"), body.to_string(), 204).await;
    assert_eq!(read(&journal, previous).await["energy"]["complete"], false);
    body["data"]["metrics"][1]["data"][0]["qty"] = json!(900);
    body["data"]["metrics"][2]["data"][0]["qty"] = json!(700);
    body["data"]["metrics"][3]["data"] = json!([]);
    for _ in 0..2 {
        check(&receiver, upload(), body.to_string(), 204).await;
    }
    let after = read(&journal, previous).await;
    assert_eq!(after["steps"]["id"], before["steps"]["id"]);
    assert_eq!(after["steps"]["value"], 0);
    assert_eq!(after["steps"]["complete"], true);
    assert_eq!(after["energy"]["value"], 900.0);
    assert_eq!(after["energy"]["complete"], true);
    assert_eq!(after["protein"]["complete"], false);
    assert_eq!(after["pending"].as_array().unwrap().len(), 1);
    assert_eq!(after["caffeine"]["complete"], false);
    assert_eq!(read(&journal, today).await["steps"]["complete"], false);
    let report = read(
        &journal,
        "/api/v1/analytics?start=2024-03-31&end=2024-04-01",
    )
    .await;
    assert_eq!(report["days"][0]["steps"]["complete"], true);
    assert_eq!(report["days"][1]["steps"]["complete"], false);
    body["data"]["metrics"][0]["data"][0]["qty"] = json!(12);
    check(&receiver, upload(), body.to_string(), 204).await;
    let corrected = read(&journal, previous).await;
    assert_eq!(corrected["steps"], after["steps"]);
    assert_eq!(corrected["pending"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn variable_step_labels_share_one_daily_total_only_when_enabled() {
    let mut body = daily();
    body["data"]["metrics"][0]["data"][0]["source"] = json!("Counter|Other");
    let (_dir, strict, _) = setup().await;
    check(&strict, post("a"), body.to_string(), 422).await;

    let mut settings = profiles();
    settings[0]["steps"]["allow_any_source"] = json!(true);
    settings[0]["steps"]["allow_missing"] = json!(false);
    let (_dir, receiver, journal) = configured(settings).await;
    for label in [json!(null), json!(" "), json!("bad\nlabel")] {
        body["data"]["metrics"][0]["data"][0]["source"] = label;
        check(&receiver, post("a"), body.to_string(), 422).await;
    }
    for label in ["Counter|Other", "Other", "Counter"] {
        body["data"]["metrics"][0]["data"][0]["source"] = json!(label);
        check(&receiver, post("a"), body.to_string(), 204).await;
    }
    let saved = read(&journal, VIEW).await;
    assert_eq!(saved["steps"]["source"], "steps");
    assert_eq!(saved["pending"], json!([]));

    let mut other = body["data"]["metrics"][0]["data"][0].clone();
    other["source"] = json!("Other");
    other["qty"] = json!(35);
    body["data"]["metrics"][0]["data"]
        .as_array_mut()
        .unwrap()
        .push(other.clone());
    check(&receiver, post("a"), body.to_string(), 422).await;
    assert_eq!(read(&journal, VIEW).await, saved);
    body["data"]["metrics"][0]["data"] = json!([other]);
    check(&receiver, post("a"), body.to_string(), 204).await;
    let updated = read(&journal, VIEW).await;
    assert_eq!(updated["steps"]["value"], 35);
    assert_eq!(updated["steps"]["complete"], false);
    assert_eq!(updated["pending"], json!([]));
}

#[tokio::test]
async fn separate_profiles_accept_retries_and_hold_corrections() {
    let (_dir, receiver, journal) = setup().await;
    for _ in 0..2 {
        check(&receiver, post("a"), daily().to_string(), 204).await;
        check(&receiver, post("b"), weights().to_string(), 204).await;
    }
    let initial = read(&journal, VIEW).await;
    assert_eq!(initial["steps"]["value"], 0);
    assert_eq!(initial["steps"]["complete"], false);
    assert_eq!(initial["energy"]["source"], "log");
    assert_eq!(initial["weights"].as_array().unwrap().len(), 2);
    assert_eq!(
        initial["weights"][0]["observed_at"],
        "2030-04-03T00:05:00+02:00"
    );
    assert_eq!(initial["pending"], json!([]));
    let mut lower = daily();
    lower["data"]["metrics"][1]["data"][0]["qty"] = json!(700.5);
    for _ in 0..2 {
        check(&receiver, post("a"), lower.to_string(), 204).await;
        check(
            &receiver,
            post("a"),
            json!({"data":{"metrics":[]}}).to_string(),
            204,
        )
        .await;
    }
    let revised = read(&journal, VIEW).await;
    assert_eq!(revised["energy"], initial["energy"]);
    assert_eq!(revised["pending"].as_array().unwrap().len(), 1);
    assert_eq!(revised["pending"][0]["value"], 700.5);
}

#[tokio::test]
async fn no_journal_routes_or_unauthorized_writes() {
    let (_dir, receiver, journal) = setup().await;
    let header = format!("Bearer {}", "a".repeat(64));
    let body = daily().to_string();
    for method in ["GET", "PATCH", "POST"] {
        for path in ["/", DAY, VIEW, "/api/v1/habits"] {
            check(
                &receiver,
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("Authorization", &header),
                json!({"note":"example"}).to_string(),
                404,
            )
            .await;
        }
    }
    check(&journal, post("a"), body.clone(), 404).await;
    check(&receiver, Request::get(PATH), String::new(), 405).await;
    for req in [
        Request::post(PATH),
        post("c"),
        post("a").header("Authorization", &header),
    ] {
        check(&receiver, req, body.clone(), 401).await;
    }
    check(
        &receiver,
        Request::post(format!("{PATH}?extra=true")).header("Authorization", &header),
        body.clone(),
        400,
    )
    .await;
    check(
        &receiver,
        Request::post(PATH)
            .header("Authorization", &header)
            .header("Content-Type", "text/plain"),
        body.clone(),
        415,
    )
    .await;
    check(
        &receiver,
        post("a").header("Content-Encoding", "gzip"),
        body.clone(),
        415,
    )
    .await;
    check(&receiver, post("b"), body, 422).await;
    check(&receiver, post("a"), weights().to_string(), 422).await;
    assert!(read(&journal, DAY).await["note"].is_null());
    assert_eq!(read(&journal, VIEW).await["last_import"], json!({}));
}

#[tokio::test]
async fn nutrition_summaries_share_the_daily_feed_and_normalize_units() {
    let mut settings = profiles();
    for metric in ["energy", "protein", "caffeine", "daily_weight"] {
        settings[0][metric] = json!({"name":"Summary","alias":"daily",
            "allow_any_source":true,"allow_missing":true});
    }
    let (_dir, receiver, journal) = configured(settings).await;
    let mut body = daily();
    let groups = body["data"]["metrics"].as_array_mut().unwrap();
    for (name, unit, qty) in [
        ("protein", "g", 25.5),
        ("dietary_caffeine", "g", 0.075),
        ("weight_body_mass", "kg", 61.25),
        ("unknown_nutrient", "g", 0.5),
    ] {
        groups.push(json!({"name":name,"units":unit,"data":[
            {"date":"2030-04-03 00:00:00 +0200","qty":qty}
        ]}));
    }
    check(&receiver, post("a"), body.to_string(), 204).await;
    let saved = read(&journal, VIEW).await;
    assert_eq!(saved["steps"]["value"], 0);
    assert_eq!(saved["weights"][0]["value"], 61.25);
    assert_eq!(saved["energy"]["value"], 800.0);
    assert_eq!(saved["protein"]["value"], 25.5);
    assert_eq!(saved["protein"]["unit"], "g");
    assert_eq!(saved["caffeine"]["value"], 75.0);
    assert_eq!(saved["caffeine"]["unit"], "mg");
    let groups = &mut body["data"]["metrics"];
    // A second export can use different units for the same daily totals.
    groups[1]["units"] = json!("kJ");
    groups[1]["data"][0]["qty"] = json!(3347.2);
    groups[2]["name"] = json!("dietary_protein");
    groups[2]["units"] = json!("mg");
    groups[2]["data"][0]["qty"] = json!(25500);
    groups[3]["name"] = json!("caffeine");
    groups[3]["units"] = json!("mg");
    groups[3]["data"][0]["qty"] = json!(75);
    check(&receiver, post("a"), body.to_string(), 204).await;
    let replay = read(&journal, VIEW).await;
    for metric in ["energy", "protein", "caffeine"] {
        assert_eq!(replay[metric], saved[metric]);
    }
    for (i, total) in [(2, 32), (3, 120)] {
        body["data"]["metrics"][i]["data"][0]["qty"] = json!(total);
    }
    body["data"]["metrics"][1]["data"][0]["qty"] = json!(4142.16);
    body["data"]["metrics"][2]["units"] = json!("g");
    check(&receiver, post("a"), body.to_string(), 204).await;
    let updated = read(&journal, VIEW).await;
    assert_eq!(updated["pending"], json!([]));
    assert_eq!(updated["energy"]["value"], 990.0);
    assert_eq!(updated["protein"]["value"], 32.0);
    assert_eq!(updated["caffeine"]["value"], 120.0);
    // The half-thousandth must round up in either input unit.
    body["data"]["metrics"][1]["data"][0]["qty"] = json!(7531.206276);
    check(&receiver, post("a"), body.to_string(), 204).await;
    let rounded = read(&journal, VIEW).await;
    assert_eq!(rounded["energy"]["value"], 1800.002);
    body["data"]["metrics"][1]["units"] = json!("kcal");
    body["data"]["metrics"][1]["data"][0]["qty"] = json!(1800.0015);
    check(&receiver, post("a"), body.to_string(), 204).await;
    let updated = read(&journal, VIEW).await;
    assert_eq!(updated["energy"]["id"], rounded["energy"]["id"]);
    assert_eq!(updated["pending"], json!([]));
    body["data"]["metrics"][3]["units"] = json!("ml");
    check(&receiver, post("a"), body.to_string(), 422).await;
    assert_eq!(read(&journal, VIEW).await, updated);
}

#[tokio::test]
async fn daily_weight_shares_the_daily_token_and_updates_one_local_average() {
    let mut settings = profiles();
    settings.as_array_mut().unwrap().pop();
    settings[0]["daily_weight"] = json!({"name":"Scale","alias":"summary",
        "allow_any_source":true,"allow_missing":true});
    let (_dir, receiver, journal) = configured(settings).await;
    let mut body = daily();
    body["data"]["metrics"].as_array_mut().unwrap().push(json!({
        "name":"weight_body_mass","units":"kg",
        "data":[{"date":"2030-04-03 00:00:00 +0200","qty":61.25}]
    }));
    for _ in 0..2 {
        check(&receiver, post("a"), body.to_string(), 204).await;
    }
    let saved = read(&journal, VIEW).await;
    assert_eq!(saved["steps"]["value"], 0);
    assert_eq!(saved["energy"]["value"], 800.0);
    assert_eq!(saved["weights"].as_array().unwrap().len(), 1);
    assert_eq!(saved["weights"][0]["value"], 61.25);
    assert!(saved["weights"][0]["observed_at"].is_null());
    assert_eq!(saved["weights"][0]["daily_average"], true);

    let group = &mut body["data"]["metrics"][2];
    group["name"] = json!("weight");
    group["data"][0]["source"] = json!("Scale|Other");
    group["data"][0]["qty"] = json!(60.75);
    check(&receiver, post("a"), body.to_string(), 204).await;
    let updated = read(&journal, VIEW).await;
    assert_eq!(updated["pending"], json!([]));
    assert_eq!(updated["weights"].as_array().unwrap().len(), 1);
    assert_eq!(updated["weights"][0]["value"], 60.75);
    let report = read(
        &journal,
        "/api/v1/analytics?start=2030-04-03&end=2030-04-03",
    )
    .await;
    assert_eq!(
        report["days"][0]["weights"],
        json!([{"value":60.75,"unit":"kg"}])
    );

    body["data"]["metrics"][0]["data"][0]["qty"] = json!(20);
    let point = body["data"]["metrics"][2]["data"][0].clone();
    body["data"]["metrics"][2]["data"] = json!([point, point]);
    check(&receiver, post("a"), body.to_string(), 422).await;
    check(&receiver, post("a"), weights().to_string(), 422).await;
    assert_eq!(read(&journal, VIEW).await, updated);
}

#[tokio::test]
async fn body_mass_uses_the_weight_profile_and_replay_identity() {
    for unit in ["kg", "lb"] {
        let (_dir, receiver, journal) = setup().await;
        let mut original = weights();
        original["data"]["metrics"][0]["units"] = json!(unit);
        let mut export = original.clone();
        export["data"]["metrics"][0]["name"] = json!("weight_body_mass");
        check(&receiver, post("b"), export.to_string(), 204).await;
        let saved = read(&journal, VIEW).await;
        assert_eq!(saved["weights"].as_array().unwrap().len(), 2);
        assert_eq!(saved["weights"][0]["unit"], unit);
        assert_eq!(saved["weights"][0]["source"], "scale");
        assert_eq!(
            saved["weights"][0]["observed_at"],
            "2030-04-03T00:05:00+02:00"
        );
        check(&receiver, post("b"), original.to_string(), 204).await;
        let replay = read(&journal, VIEW).await;
        assert_eq!(replay["weights"], saved["weights"]);
        assert_eq!(replay["pending"], json!([]));

        check(&receiver, post("a"), export.to_string(), 422).await;
        let mut both = original;
        both["data"]["metrics"]
            .as_array_mut()
            .unwrap()
            .push(export["data"]["metrics"][0].clone());
        check(&receiver, post("b"), both.to_string(), 422).await;
        let mut bad = export.clone();
        bad["data"]["metrics"][0]["units"] = json!("g");
        check(&receiver, post("b"), bad.to_string(), 422).await;
        export["data"]["metrics"][0]["data"][0]["source"] = json!("Other");
        check(&receiver, post("b"), export.to_string(), 422).await;
        assert_eq!(read(&journal, VIEW).await, replay);
    }
}

#[tokio::test]
async fn mixed_exports_skip_unsupported_groups_and_keep_profile_boundaries() {
    let mut settings = profiles();
    settings[0].as_object_mut().unwrap().remove("energy");
    let (_dir, receiver, journal) = configured(settings).await;
    let mut body = daily();
    let groups = body["data"]["metrics"].as_array_mut().unwrap();
    let extra = json!({"name":"other_nutrient","units":"g","data":[{"different_format":true},42]});
    groups.insert(0, extra.clone());
    groups.push(weights()["data"]["metrics"][0].clone());
    groups.last_mut().unwrap()["name"] = json!("weight_body_mass");
    for _ in 0..2 {
        check(&receiver, post("a"), body.to_string(), 204).await;
    }
    let saved = read(&journal, VIEW).await;
    assert_eq!(saved["steps"]["value"], 0);
    assert!(saved["energy"].is_null());
    assert_eq!(saved["weights"], json!([]));
    assert_eq!(saved["pending"], json!([]));
    check(&receiver, post("b"), body.to_string(), 204).await;
    assert_eq!(
        read(&journal, VIEW).await["weights"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let only = json!({"data":{"metrics":[extra]}});
    check(&receiver, post("a"), only.to_string(), 204).await;
    let mut oversized = only;
    oversized["data"]["metrics"][0]["data"] = json!(vec![json!({}); 513]);
    check(&receiver, post("a"), oversized.to_string(), 413).await;
}

#[tokio::test]
async fn skipping_unknown_groups_preserves_validation_of_enabled_metrics() {
    let (_dir, receiver, journal) = setup().await;
    let mixed = daily()
        .to_string()
        .replace("dietary_energy", "active_energy");
    check(&receiver, post("a"), mixed.clone(), 204).await;
    let saved = read(&journal, VIEW).await;
    assert_eq!(saved["steps"]["value"], 0);
    assert!(saved["energy"].is_null());
    for bad in [
        mixed.replace("\"count\"", "\"wrong\""),
        mixed.replace("\"qty\":0", "\"qty\":1,\"qty\":2"),
        mixed.replace("\"active_energy\"", "\"active_energy\",\"name\":\"other\""),
    ] {
        check(&receiver, post("a"), bad, 422).await;
    }
    assert_eq!(read(&journal, VIEW).await, saved);
}

#[tokio::test]
async fn reject_the_entire_request_on_any_invalid_point() {
    let (_dir, receiver, journal) = setup().await;
    check(&receiver, post("a"), "{".into(), 400).await;
    check(&receiver, post("a"), " ".repeat(256 * 1024 + 1), 413).await;
    let mut many = weights();
    let sample = many["data"]["metrics"][0]["data"][0].clone();
    many["data"]["metrics"][0]["data"] = json!(vec![sample; 513]);
    check(&receiver, post("b"), many.to_string(), 413).await;
    let before = read(&journal, VIEW).await;
    for (field, bad) in [
        ("qty", json!(-1)),
        ("date", json!("2030-04-03 00:00:00")),
        ("date", json!("2030-04-03 01:00:00 +0200")),
        ("source", Value::Null),
        ("source", json!("other")),
        ("foodType", json!("extra")),
    ] {
        let mut data = daily();
        data["data"]["metrics"][1]["data"][0][field] = bad;
        check(&receiver, post("a"), data.to_string(), 422).await;
    }
    let original = daily().to_string();
    for bad in [
        original.replace("kcal", "watts"),
        original.replace("\"qty\":800", "\"qty\":1,\"qty\":800"),
        json!({"data":{"metrics":[],"workouts":[]}}).to_string(),
    ] {
        check(&receiver, post("a"), bad, 422).await;
    }
    assert_eq!(read(&journal, VIEW).await, before);
}

#[tokio::test]
async fn require_private_configuration_and_support_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let pool = open(&dir.path().join("test.sqlite")).await.unwrap();
    let file = dir.path().join("config");
    let load = || imports::router(pool.clone(), &file);
    assert!(load().is_none());
    fs::write(&file, profiles().to_string()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(load().is_none());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    for field in ["allow_missing", "allow_any_source"] {
        let mut invalid = profiles();
        invalid[1]["weight"][field] = json!(true);
        fs::write(&file, invalid.to_string()).unwrap();
        assert!(load().is_none());
    }
    let mut config = profiles();
    config[0]["token"] = config[1]["token"].clone();
    fs::write(&file, config.to_string()).unwrap();
    assert!(load().is_none());
    config[0]["token"] = json!("c".repeat(64));
    fs::write(&file, config.to_string()).unwrap();
    let rotated = load().unwrap();
    check(&rotated, post("a"), daily().to_string(), 401).await;
    check(&rotated, post("c"), daily().to_string(), 204).await;
}
