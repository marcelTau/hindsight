use crate::{
    Error, Reply, date, invalid,
    measurements::{amount, local_day, manual_total, total_unit},
};
use axum::{
    Json, Router,
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    routing::get,
};
use serde_json::{Value, json};
use sqlx::{Row, SqliteConnection, SqlitePool};

pub(super) fn routes() -> Router<SqlitePool> {
    Router::new().route("/api/v1/days/{day}/measurements", get(read).patch(edit))
}

async fn view(db: &mut SqliteConnection, day: &str) -> Reply {
    let mut result = json!({"day":day,"steps":null,"energy":null,"protein":null,"caffeine":null,"weights":[],"last_import":{}});
    for row in sqlx::query(
        "SELECT metric, max(received_at) AS latest FROM measurements
        WHERE day = ? AND received_at IS NOT NULL GROUP BY metric",
    )
    .bind(day)
    .fetch_all(&mut *db)
    .await?
    {
        result["last_import"][row.get::<&str, _>("metric")] = json!(row.get::<String, _>("latest"));
    }
    let rows = sqlx::query(
        "SELECT * FROM measurements WHERE day = ?
        AND state = 'current' AND amount IS NOT NULL ORDER BY unixepoch(observed_at), id",
    )
    .bind(day)
    .fetch_all(db)
    .await?;
    for row in rows {
        let metric: &str = row.get("metric");
        let amount: i64 = row.get("amount");
        let value = if metric == "steps" {
            json!(amount)
        } else {
            json!(amount as f64 / 1000.0)
        };
        let mut reading = json!({"id":row.get::<i64,_>("id"),"metric":metric,"value":value,
            "unit":row.get::<&str,_>("unit"),"source":row.get::<&str,_>("source"),
            "observed_at":row.get::<Option<String>,_>("observed_at")});
        if metric == "weight" && reading["observed_at"].is_null() && reading["source"] != "manual" {
            reading["daily_average"] = json!(true);
        }
        if metric == "weight" {
            result["weights"].as_array_mut().unwrap().push(reading);
        } else {
            result[metric] = reading;
        }
    }
    Ok(Json(result))
}

async fn read(State(pool): State<SqlitePool>, Path(day): Path<String>) -> Reply {
    date(&day, "day")?;
    let mut conn = pool.acquire().await?;
    view(&mut conn, &day).await
}

fn conflict() -> Error {
    Error(StatusCode::CONFLICT, "id".into(), "stale_measurement")
}

fn id(value: &Value) -> Result<i64, Error> {
    value
        .as_i64()
        .filter(|v| *v > 0)
        .ok_or_else(|| invalid("id"))
}

async fn retire_weight(db: &mut SqliteConnection, day: &str, id: i64) -> Result<(), Error> {
    let changed = sqlx::query(
        "UPDATE measurements SET state='retired'
        WHERE day=? AND id=? AND metric='weight' AND state='current'",
    )
    .bind(day)
    .bind(id)
    .execute(db)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(conflict());
    }
    Ok(())
}

async fn set(db: &mut SqliteConnection, day: &str, body: &Value) -> Result<(), Error> {
    let metric = body["metric"].as_str().ok_or_else(|| invalid("metric"))?;
    let number = || body["value"].as_f64().ok_or_else(|| invalid("value"));
    if metric == "weight" {
        let unit = body["unit"].as_str().ok_or_else(|| invalid("unit"))?;
        let amount = amount(metric, unit, number()?).ok_or_else(|| invalid("value"))?;
        let time = match &body["observed_at"] {
            Value::Null => None,
            Value::String(t) if local_day(t, false) == Some(day) => Some(t.as_str()),
            _ => return Err(invalid("observed_at")),
        };
        if let Some(target) = body.get("id") {
            let target = id(target)?;
            // Editing a summary as a manual weigh-in would count an average
            // alongside the readings it represents. Clear it or add a reading.
            let summary: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM measurements WHERE id=? AND day=?
                 AND metric='weight' AND source!='manual' AND observed_at IS NULL)",
            )
            .bind(target)
            .bind(day)
            .fetch_one(&mut *db)
            .await?;
            if summary {
                return Err(conflict());
            }
            retire_weight(db, day, target).await?;
        }
        super::measurements::retire_weight_slot(db, day, time).await?;
        sqlx::query(
            "INSERT INTO measurements(day,metric,amount,unit,source,observed_at,state)
            VALUES(?,'weight',?,?,'manual',?,'current')",
        )
        .bind(day)
        .bind(amount)
        .bind(unit)
        .bind(time)
        .execute(db)
        .await?;
    } else {
        let unit = total_unit(metric).ok_or_else(|| invalid("metric"))?;
        let amount = if body["value"].is_null() {
            None
        } else {
            Some(amount(metric, unit, number()?).ok_or_else(|| invalid("value"))?)
        };
        manual_total(db, day, metric, amount).await?;
    }
    Ok(())
}

async fn edit(
    State(pool): State<SqlitePool>,
    Path(day): Path<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Reply {
    date(&day, "day")?;
    let Json(body) =
        body.map_err(|_| Error(StatusCode::BAD_REQUEST, "body".into(), "invalid_request"))?;
    let action = body["action"].as_str().ok_or_else(|| invalid("action"))?;
    let keys: &[&str] = match action {
        "clear" => &["id"],
        "set" if body["metric"] == "weight" => &["metric", "value", "unit", "observed_at"],
        "set" => &["metric", "value"],
        _ => return Err(invalid("action")),
    };
    let optional_id = action == "set" && body["metric"] == "weight" && body.get("id").is_some();
    if keys.iter().any(|k| body.get(*k).is_none())
        || body.as_object().unwrap().len() != 1 + keys.len() + usize::from(optional_id)
    {
        return Err(invalid("body"));
    }

    let mut tx = pool.begin().await?;
    match action {
        "set" => set(&mut tx, &day, &body).await?,
        "clear" => retire_weight(&mut tx, &day, id(&body["id"])?).await?,
        _ => unreachable!(),
    }
    let result = view(&mut tx, &day).await?;
    tx.commit().await?;
    Ok(result)
}
