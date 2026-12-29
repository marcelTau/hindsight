use crate::{
    Error, Reply, date, invalid,
    measurements::{amount, local_day, manual_total},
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
    let mut result =
        json!({"day":day,"steps":null,"energy":null,"weights":[],"pending":[],"last_import":{}});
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
        AND state != 'retired' AND amount IS NOT NULL ORDER BY unixepoch(observed_at), id",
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
            "observed_at":row.get::<Option<String>,_>("observed_at"),"complete":row.get::<bool,_>("complete")});
        if metric == "weight" && reading["observed_at"].is_null() && reading["source"] != "manual" {
            reading["daily_average"] = json!(true);
        }
        if row.get::<&str, _>("state") == "pending" {
            result["pending"].as_array_mut().unwrap().push(reading);
        } else if metric == "weight" {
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

async fn accept(
    db: &mut SqliteConnection,
    day: &str,
    candidate: i64,
    replace: &Value,
) -> Result<(), Error> {
    let metric: String = sqlx::query_scalar(
        "SELECT metric FROM measurements
        WHERE day=? AND id=? AND state='pending'",
    )
    .bind(day)
    .bind(candidate)
    .fetch_optional(&mut *db)
    .await?
    .ok_or_else(conflict)?;
    if metric == "weight" {
        if !replace.is_null() {
            retire_weight(db, day, id(replace)?).await?;
        }
        // An aggregate cannot be accepted as a second daily average.
        let duplicate: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM measurements p JOIN measurements c USING(day, metric)
             WHERE p.id=? AND p.observed_at IS NULL AND c.observed_at IS NULL
             AND c.source!='manual' AND c.state='current')",
        )
        .bind(candidate)
        .fetch_one(&mut *db)
        .await?;
        if duplicate {
            return Err(conflict());
        }
    } else {
        // Require the id the user actually saw. A cleared total has no visible id.
        let current: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM measurements
            WHERE day=? AND metric=? AND state='current' AND amount IS NOT NULL",
        )
        .bind(day)
        .bind(&metric)
        .fetch_optional(&mut *db)
        .await?;
        if *replace != json!(current) {
            return Err(conflict());
        }
        sqlx::query(
            "UPDATE measurements SET state='retired'
            WHERE day=? AND metric=? AND state='current'",
        )
        .bind(day)
        .bind(metric)
        .execute(&mut *db)
        .await?;
    }
    sqlx::query("UPDATE measurements SET state='current' WHERE id=?")
        .bind(candidate)
        .execute(db)
        .await?;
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
            Value::String(t) if local_day(t, false) == Some(day) => Some(t),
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
        sqlx::query(
            "INSERT INTO measurements(day,metric,amount,unit,source,observed_at,complete,state)
            VALUES(?,'weight',?,?,'manual',?,1,'current')",
        )
        .bind(day)
        .bind(amount)
        .bind(unit)
        .bind(time)
        .execute(db)
        .await?;
    } else {
        let unit = match metric {
            "steps" => "steps",
            "energy" => "kcal",
            _ => return Err(invalid("metric")),
        };
        let complete = body["complete"]
            .as_bool()
            .ok_or_else(|| invalid("complete"))?;
        let amount = if body["value"].is_null() && !complete {
            None
        } else {
            Some(amount(metric, unit, number()?).ok_or_else(|| invalid("value"))?)
        };
        manual_total(db, day, metric, amount, complete).await?;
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
        "confirm" | "dismiss" | "clear" => &["id"],
        "accept" => &["id", "replace"],
        "set" if body["metric"] == "weight" => &["metric", "value", "unit", "observed_at"],
        "set" => &["metric", "value", "complete"],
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
        "accept" => accept(&mut tx, &day, id(&body["id"])?, &body["replace"]).await?,
        _ => {
            let query = if action == "confirm" {
                "UPDATE measurements SET complete=1 WHERE day=? AND id=? AND state='current'
                 AND metric!='weight' AND amount IS NOT NULL"
            } else {
                "UPDATE measurements SET state='retired' WHERE day=? AND id=? AND state='pending'"
            };
            let changed = sqlx::query(query)
                .bind(&day)
                .bind(id(&body["id"])?)
                .execute(&mut *tx)
                .await?;
            if changed.rows_affected() != 1 {
                return Err(conflict());
            }
        }
    }
    let result = view(&mut tx, &day).await?;
    tx.commit().await?;
    Ok(result)
}
