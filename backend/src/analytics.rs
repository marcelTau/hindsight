use std::collections::HashMap;

use axum::{
    Json, Router,
    extract::{Query, State},
    http::Uri,
    routing::get,
};
use chrono::NaiveDate;
use serde::Serialize;
use serde_json::json;
use sqlx::{Row, SqlitePool};

use crate::{Error, Reply, date, habits, invalid};

const MAX_DAYS: i64 = 3660;

pub(super) fn routes() -> Router<SqlitePool> {
    Router::new().route("/api/v1/analytics", get(read))
}

fn requested_range(uri: &Uri) -> Result<(NaiveDate, NaiveDate), Error> {
    if uri
        .query()
        .is_some_and(|query| !query.is_empty() && query.split('&').any(|pair| !pair.contains('=')))
    {
        return Err(invalid("query"));
    }
    let Query(params) =
        Query::<Vec<(String, String)>>::try_from_uri(uri).map_err(|_| invalid("query"))?;
    let mut start = None;
    let mut end = None;
    for (key, value) in params {
        match key.as_str() {
            "start" if start.is_none() => start = Some(date(&value, &key)?),
            "end" if end.is_none() => end = Some(date(&value, &key)?),
            _ => return Err(invalid(&key)),
        }
    }
    let start = start.ok_or_else(|| invalid("start"))?;
    let end = end.ok_or_else(|| invalid("end"))?;
    if !(0..MAX_DAYS).contains(&(end - start).num_days()) {
        return Err(invalid("end"));
    }
    Ok((start, end))
}

#[derive(Default, Serialize)]
struct Readings {
    happiness: Option<i32>,
    steps: Option<DailyTotal<i64>>,
    energy: Option<DailyTotal<f64>>,
    weights: Vec<Weight>,
    checked: Vec<i64>,
}

#[derive(Serialize)]
struct DailyTotal<T> {
    value: T,
    complete: bool,
}

#[derive(Serialize)]
struct Weight {
    value: f64,
    unit: String,
}

#[derive(Serialize)]
struct Day {
    day: String,
    #[serde(flatten)]
    readings: Readings,
}

async fn read(State(pool): State<SqlitePool>, uri: Uri) -> Reply {
    let (start, end) = requested_range(&uri)?;
    let first = start.to_string();
    let last = end.to_string();
    let mut tx = pool.begin().await?;
    let mut readings = HashMap::<String, Readings>::new();

    let habits = sqlx::query(
        "SELECT id, name, start_day, end_day FROM habits
         WHERE start_day <= ?2 AND (end_day IS NULL OR end_day >= ?1) ORDER BY id",
    )
    .bind(&first)
    .bind(&last)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(habits::definition)
    .collect::<Result<Vec<_>, _>>()?;

    for (day, happiness) in sqlx::query_as::<_, (String, i32)>(
        "SELECT day, happiness FROM days WHERE day BETWEEN ? AND ? AND happiness IS NOT NULL",
    )
    .bind(&first)
    .bind(&last)
    .fetch_all(&mut *tx)
    .await?
    {
        readings.entry(day).or_default().happiness = Some(happiness);
    }

    // Keep Track's ordering by instant, with undated weigh-ins first, but omit source metadata.
    for row in sqlx::query(
        "SELECT day, metric, amount, unit, complete FROM measurements
         WHERE day BETWEEN ? AND ? AND state = 'current' AND amount IS NOT NULL
         ORDER BY day, unixepoch(observed_at), id",
    )
    .bind(&first)
    .bind(&last)
    .fetch_all(&mut *tx)
    .await?
    {
        let day = readings.entry(row.try_get("day")?).or_default();
        let amount: i64 = row.try_get("amount")?;
        match row.try_get::<&str, _>("metric")? {
            "steps" => {
                day.steps = Some(DailyTotal {
                    value: amount,
                    complete: row.try_get("complete")?,
                })
            }
            "energy" => {
                day.energy = Some(DailyTotal {
                    value: amount as f64 / 1000.0,
                    complete: row.try_get("complete")?,
                })
            }
            "weight" => day.weights.push(Weight {
                value: amount as f64 / 1000.0,
                unit: row.try_get("unit")?,
            }),
            _ => return Err(sqlx::Error::Protocol("Unexpected measurement metric".into()).into()),
        }
    }

    // Visit overlapping habits first so their marks use the (habit_id, day) index.
    for (day, id) in sqlx::query_as::<_, (String, i64)>(
        "SELECT o.day, h.id FROM habits h CROSS JOIN habit_outcomes o ON h.id = o.habit_id
         WHERE h.start_day <= ?2 AND (h.end_day IS NULL OR h.end_day >= ?1)
         AND o.day BETWEEN ?1 AND ?2 AND o.outcome = 'completed'
         AND o.day >= h.start_day AND (h.end_day IS NULL OR o.day <= h.end_day)
         ORDER BY h.id",
    )
    .bind(&first)
    .bind(&last)
    .fetch_all(&mut *tx)
    .await?
    {
        readings.entry(day).or_default().checked.push(id);
    }
    tx.commit().await?;

    let days: Vec<_> = start
        .iter_days()
        .take_while(|day| *day <= end)
        .map(|day| {
            let day = day.to_string();
            let readings = readings.remove(&day).unwrap_or_default();
            Day { day, readings }
        })
        .collect();
    Ok(Json(
        json!({"start": first, "end": last, "habits": habits, "days": days}),
    ))
}
