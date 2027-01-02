use std::collections::HashMap;

use axum::{Json, Router, http::Uri, routing::get};
use serde::Serialize;
use serde_json::json;
use sqlx::Row;

use crate::{
    Reply, habits,
    journal_access::{Journal, JournalContext, Scope},
    requested_range,
};

pub(super) fn routes() -> Router<Journal> {
    Router::new().route("/api/v1/analytics", get(read))
}

#[derive(Default, Serialize)]
struct Readings {
    happiness: Option<i32>,
    steps: Option<DailyTotal<i64>>,
    energy: Option<DailyTotal<f64>>,
    protein: Option<DailyTotal<f64>>,
    caffeine: Option<DailyTotal<f64>>,
    weights: Vec<Weight>,
    checked: Vec<i64>,
}

#[derive(Serialize)]
struct DailyTotal<T> {
    value: T,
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

async fn read(context: JournalContext, uri: Uri) -> Reply {
    let (start, end) = requested_range(&uri)?;
    let first = start.to_string();
    let last = end.to_string();
    let (mut tx, scope) = context.read().await?;
    let mut readings = HashMap::<String, Readings>::new();

    let habit_query = match scope {
        Scope::Legacy => sqlx::query(
            "SELECT id, name, start_day, end_day FROM habits
             WHERE start_day <= ?2 AND (end_day IS NULL OR end_day >= ?1) ORDER BY id",
        )
        .bind(&first)
        .bind(&last),
        Scope::Household(account) => sqlx::query(
            "SELECT id, name, start_day, end_day FROM habits
             WHERE account_id = ?3 AND start_day <= ?2 AND (end_day IS NULL OR end_day >= ?1)
             ORDER BY id",
        )
        .bind(&first)
        .bind(&last)
        .bind(account),
    };
    let mut habits = habit_query
        .fetch_all(&mut *tx)
        .await?
        .iter()
        .map(habits::definition)
        .collect::<Result<Vec<_>, _>>()?;

    habits::apply_order(&mut tx, scope, &mut habits).await?;

    let happiness_query = match scope {
        Scope::Legacy => sqlx::query_as::<_, (String, i32)>(
            "SELECT day, happiness FROM days WHERE day BETWEEN ? AND ? AND happiness IS NOT NULL",
        )
        .bind(&first)
        .bind(&last),
        Scope::Household(account) => sqlx::query_as(
            "SELECT day, happiness FROM days
             WHERE day BETWEEN ? AND ? AND account_id = ? AND happiness IS NOT NULL",
        )
        .bind(&first)
        .bind(&last)
        .bind(account),
    };
    for (day, happiness) in happiness_query.fetch_all(&mut *tx).await? {
        readings.entry(day).or_default().happiness = Some(happiness);
    }

    let measurement_query = match scope {
        Scope::Legacy => sqlx::query(
            "SELECT day, metric, amount, unit FROM measurements
             WHERE day BETWEEN ? AND ? AND state = 'current' AND amount IS NOT NULL
             ORDER BY day, unixepoch(observed_at), id",
        ).bind(&first).bind(&last),
        Scope::Household(account) => sqlx::query(
            "SELECT day, metric, amount, unit FROM measurements
             WHERE day BETWEEN ? AND ? AND account_id = ? AND state = 'current' AND amount IS NOT NULL
             ORDER BY day, unixepoch(observed_at), id",
        ).bind(&first).bind(&last).bind(account),
    };
    for row in measurement_query.fetch_all(&mut *tx).await? {
        let day = readings.entry(row.try_get("day")?).or_default();
        let amount: i64 = row.try_get("amount")?;
        match row.try_get::<&str, _>("metric")? {
            "steps" => day.steps = Some(DailyTotal { value: amount }),
            metric @ ("energy" | "protein" | "caffeine") => {
                let slot = match metric {
                    "protein" => &mut day.protein,
                    "caffeine" => &mut day.caffeine,
                    _ => &mut day.energy,
                };
                *slot = Some(DailyTotal {
                    value: amount as f64 / 1000.0,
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
    let outcomes_query = match scope {
        Scope::Legacy => sqlx::query_as::<_, (String, i64)>(
            "SELECT o.day, h.id FROM habits h CROSS JOIN habit_outcomes o ON h.id = o.habit_id
             WHERE h.start_day <= ?2 AND (h.end_day IS NULL OR h.end_day >= ?1)
             AND o.day BETWEEN ?1 AND ?2 AND o.outcome = 'completed'
             AND o.day >= h.start_day AND (h.end_day IS NULL OR o.day <= h.end_day)
             ORDER BY h.id",
        ).bind(&first).bind(&last),
        Scope::Household(account) => sqlx::query_as(
            "SELECT o.day, h.id FROM habits h
             CROSS JOIN habit_outcomes o ON h.id = o.habit_id AND h.account_id = o.account_id
             WHERE h.account_id = ?3 AND h.start_day <= ?2 AND (h.end_day IS NULL OR h.end_day >= ?1)
             AND o.day BETWEEN ?1 AND ?2 AND o.outcome = 'completed'
             AND o.day >= h.start_day AND (h.end_day IS NULL OR o.day <= h.end_day)
             ORDER BY h.id",
        ).bind(&first).bind(&last).bind(account),
    };
    for (day, id) in outcomes_query.fetch_all(&mut *tx).await? {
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
