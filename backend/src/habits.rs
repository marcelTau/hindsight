use axum::{
    Json, Router,
    extract::{Path, Query, rejection::JsonRejection},
    http::StatusCode,
    routing::{get, patch, put},
};
use serde_json::{Value, json};
use sqlx::{Row, SqliteConnection, sqlite::SqliteRow};

use crate::{
    Error, Group, Reply, date, invalid,
    journal_access::{Journal, JournalContext, Scope},
    week_dates,
};

pub(super) fn routes() -> Router<Journal> {
    Router::new()
        .route("/api/v1/habits", get(week).post(create))
        .route("/api/v1/habits/order", put(reorder))
        .route("/api/v1/habits/{id}", patch(update))
        .route("/api/v1/days/{day}/habits", get(read))
        .route("/api/v1/days/{day}/habits/{id}", put(record))
        .route("/api/v1/comparisons/habits/{id}", get(compare))
}

type Body = Result<Json<Value>, JsonRejection>;

fn fields(body: Body, allowed: &[&str]) -> Result<Value, Error> {
    let Json(value) =
        body.map_err(|_| Error(StatusCode::BAD_REQUEST, "body".into(), "invalid_request"))?;
    let object = value
        .as_object()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| invalid("body"))?;
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid(key));
        }
    }
    Ok(value)
}

fn name(value: &Value) -> Result<&str, Error> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0'))
        .ok_or_else(|| invalid("name"))
}

pub(super) fn definition(row: &SqliteRow) -> Result<Value, Error> {
    Ok(json!({
        "id":row.try_get::<i64,_>("id")?,
        "name":row.try_get::<String,_>("name")?,
        "start_day":row.try_get::<String,_>("start_day")?,
        "end_day":row.try_get::<Option<String>,_>("end_day")?
    }))
}

// Dates filter visibility only. Keep one order across the complete journal.
async fn order(db: &mut SqliteConnection, scope: Scope) -> Result<Vec<i64>, Error> {
    let query = match scope {
        Scope::Legacy => sqlx::query_scalar(
            "SELECT h.id FROM habits h LEFT JOIN habit_order p ON p.habit_id=h.id
             ORDER BY p.position NULLS LAST, h.id",
        ),
        Scope::Household(account) => sqlx::query_scalar(
            "SELECT h.id FROM habits h LEFT JOIN habit_order p ON p.habit_id=h.id
             WHERE h.account_id=? ORDER BY p.position NULLS LAST, h.id",
        )
        .bind(account),
    };
    Ok(query.fetch_all(db).await?)
}

pub(super) async fn apply_order(
    db: &mut SqliteConnection,
    scope: Scope,
    rows: &mut [Value],
) -> Result<(), Error> {
    if rows.len() < 2
        || !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='habit_order')",
        )
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(());
    }
    let positions: std::collections::HashMap<_, _> = order(db, scope)
        .await?
        .into_iter()
        .enumerate()
        .map(|(rank, id)| (id, rank))
        .collect();
    rows.sort_by_key(|row| {
        row["id"]
            .as_i64()
            .and_then(|id| positions.get(&id))
            .copied()
            .unwrap_or(usize::MAX)
    });
    Ok(())
}

async fn reorder(context: JournalContext, body: Body) -> Reply {
    let body = fields(body, &["id", "after"])?;
    let id = body["id"].as_i64().ok_or_else(|| invalid("id"))?;
    let after = body.get("after").ok_or_else(|| invalid("after"))?;
    let (mut tx, scope) = context.write().await?;
    sqlx::query(include_str!("../migrations/009_habit_order.sql"))
        .execute(&mut *tx)
        .await?;
    // Only move IDs resolved inside this session's write transaction.
    let mut ids = order(&mut tx, scope).await?;
    let from = ids
        .iter()
        .position(|&v| v == id)
        .ok_or_else(|| invalid("id"))?;
    ids.remove(from);
    let to = if after.is_null() {
        0
    } else {
        let previous = after.as_i64().ok_or_else(|| invalid("after"))?;
        ids.iter()
            .position(|&v| v == previous)
            .ok_or_else(|| invalid("after"))?
            + 1
    };
    ids.insert(to, id);
    sqlx::query(
        "INSERT INTO habit_order(habit_id,position)
         SELECT value,key FROM json_each(?) WHERE true
         ON CONFLICT(habit_id) DO UPDATE SET position=excluded.position
         WHERE habit_order.position<>excluded.position",
    )
    .bind(json!(ids).to_string())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"ids": ids})))
}

async fn create(context: JournalContext, body: Body) -> Reply {
    let body = fields(body, &["name", "start_day"])?;
    let start = body["start_day"]
        .as_str()
        .ok_or_else(|| invalid("start_day"))?;
    date(start, "start_day")?;
    let name = name(&body["name"])?;
    let (mut tx, scope) = context.write().await?;
    let query = match scope {
        Scope::Legacy => sqlx::query("INSERT INTO habits(name,start_day) VALUES(?,?) RETURNING *"),
        Scope::Household(account_id) => {
            sqlx::query("INSERT INTO habits(account_id,name,start_day) VALUES(?,?,?) RETURNING *")
                .bind(account_id)
        }
    };
    let row = query.bind(name).bind(start).fetch_one(&mut *tx).await?;
    let result = definition(&row)?;
    tx.commit().await?;
    Ok(Json(result))
}

async fn period(
    db: &mut SqliteConnection,
    scope: Scope,
    id: i64,
) -> Result<(String, Option<String>), Error> {
    let query = match scope {
        Scope::Legacy => sqlx::query_as("SELECT start_day,end_day FROM habits WHERE id=?"),
        Scope::Household(account_id) => {
            sqlx::query_as("SELECT start_day,end_day FROM habits WHERE account_id=? AND id=?")
                .bind(account_id)
        }
    };
    query
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error(StatusCode::NOT_FOUND, "id".into(), "not_found"))
}

async fn update(context: JournalContext, Path(id): Path<String>, body: Body) -> Reply {
    let id = id.parse::<i64>().map_err(|_| invalid("id"))?;
    let body = fields(body, &["name", "start_day", "end_day"])?;
    let rename = body.get("name").map(name).transpose()?;
    let (mut tx, scope) = context.write().await?;
    let (original, archived) = period(&mut tx, scope, id).await?;
    let start = if let Some(value) = body.get("start_day") {
        let day = value.as_str().ok_or_else(|| invalid("start_day"))?;
        date(day, "start_day")?;
        // Only extend the period. Moving it forward could hide existing checks.
        if day > original.as_str() {
            return Err(invalid("start_day"));
        }
        day
    } else {
        &original
    };
    let mut end = None;
    if let Some(value) = body.get("end_day") {
        let day = value.as_str().ok_or_else(|| invalid("end_day"))?;
        date(day, "end_day")?;
        if day < start {
            return Err(invalid("end_day"));
        }
        let query = match scope {
            Scope::Legacy => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM habit_outcomes WHERE habit_id=? AND day>?)",
            ),
            Scope::Household(account_id) => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM habit_outcomes WHERE account_id=? AND habit_id=? AND day>?)",
            )
            .bind(account_id),
        };
        let later: bool = query.bind(id).bind(day).fetch_one(&mut *tx).await?;
        if later || archived.is_some_and(|existing| existing != day) {
            return Err(Error(
                StatusCode::CONFLICT,
                "end_day".into(),
                "archive_conflict",
            ));
        }
        end = Some(day);
    }
    let query = match scope {
        Scope::Legacy => sqlx::query(
            "UPDATE habits SET name=coalesce(?,name), start_day=?, end_day=coalesce(?,end_day)
             WHERE id=? RETURNING *",
        ),
        Scope::Household(account_id) => sqlx::query(
            "UPDATE habits SET name=coalesce(?2,name), start_day=?3, end_day=coalesce(?4,end_day)
             WHERE account_id=?1 AND id=?5 RETURNING *",
        )
        .bind(account_id),
    };
    let row = query
        .bind(rename)
        .bind(start)
        .bind(end)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let result = definition(&row)?;
    tx.commit().await?;
    Ok(Json(result))
}

async fn list(db: &mut SqliteConnection, scope: Scope, day: &str) -> Reply {
    let query = match scope {
        Scope::Legacy => sqlx::query(
            "SELECT h.*, ?1 >= start_day AND (end_day IS NULL OR ?1 <= end_day) AS active, outcome
             FROM habits h LEFT JOIN habit_outcomes o ON h.id=o.habit_id AND o.day=?1
             ORDER BY h.id",
        ),
        Scope::Household(account_id) => sqlx::query(
            "SELECT h.*, ?2 >= start_day AND (end_day IS NULL OR ?2 <= end_day) AS active, outcome
             FROM habits h LEFT JOIN habit_outcomes o
                 ON h.account_id=o.account_id AND h.id=o.habit_id AND o.day=?2
             WHERE h.account_id=?1 ORDER BY h.id",
        )
        .bind(account_id),
    };
    let rows = query.bind(day).fetch_all(&mut *db).await?;
    let mut habits = Vec::new();
    for row in rows {
        let mut item = definition(&row)?;
        item["active"] = json!(row.try_get::<bool, _>("active")?);
        item["outcome"] = json!(row.try_get::<Option<String>, _>("outcome")?);
        habits.push(item);
    }
    apply_order(db, scope, &mut habits).await?;
    Ok(Json(json!({"day":day,"habits":habits})))
}

async fn read(context: JournalContext, Path(day): Path<String>) -> Reply {
    date(&day, "day")?;
    let (mut tx, scope) = context.read().await?;
    let result = list(&mut tx, scope, &day).await?;
    tx.commit().await?;
    Ok(result)
}

fn requested_week(params: &[(String, String)]) -> Result<Vec<String>, Error> {
    let [(key, start)] = params else {
        return Err(invalid("start"));
    };
    if key != "start" {
        return Err(invalid(key));
    }
    week_dates(date(start, "start")?)
}

async fn week(context: JournalContext, Query(params): Query<Vec<(String, String)>>) -> Reply {
    let dates = requested_week(&params)?;
    // Return only habits overlapping this week, even when none of their boxes are checked.
    let (mut tx, scope) = context.read().await?;
    let query = match scope {
        Scope::Legacy => sqlx::query(
            "SELECT h.*, o.day FROM habits h
             LEFT JOIN habit_outcomes o ON h.id=o.habit_id AND o.outcome='completed'
                 AND o.day BETWEEN ?1 AND ?2
             WHERE h.start_day<=?2 AND (h.end_day IS NULL OR h.end_day>=?1)
             ORDER BY h.id, o.day",
        ),
        Scope::Household(account_id) => sqlx::query(
            "SELECT h.*, o.day FROM habits h
             LEFT JOIN habit_outcomes o ON h.account_id=o.account_id AND h.id=o.habit_id
                 AND o.outcome='completed' AND o.day BETWEEN ?2 AND ?3
             WHERE h.account_id=?1 AND h.start_day<=?3 AND (h.end_day IS NULL OR h.end_day>=?2)
             ORDER BY h.id, o.day",
        )
        .bind(account_id),
    };
    let rows = query
        .bind(&dates[0])
        .bind(&dates[6])
        .fetch_all(&mut *tx)
        .await?;
    let mut habits = Vec::new();
    for group in rows.chunk_by(|a, b| a.get::<i64, _>("id") == b.get::<i64, _>("id")) {
        let mut item = definition(&group[0])?;
        let checked: Vec<String> = group
            .iter()
            .filter_map(|row| row.get::<Option<String>, _>("day"))
            .collect();
        item["checked"] = json!(checked);
        habits.push(item);
    }
    apply_order(&mut tx, scope, &mut habits).await?;
    tx.commit().await?;
    Ok(Json(json!({"habits":habits})))
}

async fn compare(
    context: JournalContext,
    Path(id): Path<String>,
    Query(params): Query<Vec<(String, String)>>,
) -> Reply {
    let id = id.parse::<i64>().map_err(|_| invalid("id"))?;
    let dates = requested_week(&params)?;
    let start = dates[0].clone();
    let mut completed = Group::default();
    let mut unchecked = Group::default();
    let mut excluded = Vec::new();
    let mut outside = Vec::new();
    let mut days = Vec::new();
    let (mut tx, scope) = context.read().await?;
    let (first, last) = period(&mut tx, scope, id).await?;
    for day in dates {
        let query = match scope {
            Scope::Legacy => sqlx::query_as(
                "SELECT happiness, outcome FROM (SELECT ?1 AS day) d
                 LEFT JOIN days USING(day)
                 LEFT JOIN habit_outcomes o ON o.day=d.day AND o.habit_id=?2",
            ),
            Scope::Household(account_id) => sqlx::query_as(
                "SELECT happiness, outcome FROM (SELECT ?1 AS account_id, ?2 AS day) d
                 LEFT JOIN days j ON j.account_id=d.account_id AND j.day=d.day
                 LEFT JOIN habit_outcomes o ON o.account_id=d.account_id AND o.day=d.day AND o.habit_id=?3",
            )
            .bind(account_id),
        };
        let (score, outcome): (Option<i32>, Option<String>) =
            query.bind(&day).bind(id).fetch_one(&mut *tx).await?;
        // A date before creation or after the last active day is outside
        // coverage, even when the writer rated that day.
        let reason = if day < first || last.as_ref().is_some_and(|end| &day > end) {
            outside.push(day.clone());
            Some("outside_period")
        } else if let Some(rating) = score {
            // Old explicit skips and empty cells both belong to the unchecked group.
            if outcome.as_deref() == Some("completed") {
                completed.add(&day, rating);
            } else {
                unchecked.add(&day, rating);
            }
            None
        } else {
            excluded.push(day.clone());
            Some("missing_rating")
        };
        days.push(json!({"day":day,"happiness":score,"checked":outcome.as_deref()==Some("completed"),"reason":reason}));
    }
    tx.commit().await?;
    Ok(Json(json!({
        "start":start,"habit_id":id,"days":days,
        "completed":completed.summary(),"unchecked":unchecked.summary(),
        "excluded":{"count":excluded.len(),"dates":excluded},
        "outside":{"count":outside.len(),"dates":outside}
    })))
}

async fn record(
    context: JournalContext,
    Path((day, id)): Path<(String, String)>,
    body: Body,
) -> Reply {
    date(&day, "day")?;
    let id = id.parse::<i64>().map_err(|_| invalid("id"))?;
    let body = fields(body, &["outcome"])?;
    let (mut tx, scope) = context.write().await?;
    let (start, end) = period(&mut tx, scope, id).await?;
    if day < start || end.is_some_and(|last| day > last) {
        return Err(invalid("day"));
    }
    match &body["outcome"] {
        Value::Null => {
            let query = match scope {
                Scope::Legacy => {
                    sqlx::query("DELETE FROM habit_outcomes WHERE habit_id=? AND day=?")
                }
                Scope::Household(account_id) => sqlx::query(
                    "DELETE FROM habit_outcomes WHERE account_id=? AND habit_id=? AND day=?",
                )
                .bind(account_id),
            };
            query.bind(id).bind(&day).execute(&mut *tx).await?;
        }
        Value::String(value) if matches!(value.as_str(), "completed" | "skipped") => {
            let query = match scope {
                Scope::Legacy => sqlx::query(
                    "INSERT INTO habit_outcomes(habit_id,day,outcome) VALUES(?,?,?)
                     ON CONFLICT(habit_id,day) DO UPDATE SET outcome=excluded.outcome",
                ),
                Scope::Household(account_id) => sqlx::query(
                    "INSERT INTO habit_outcomes(account_id,habit_id,day,outcome) VALUES(?,?,?,?)
                     ON CONFLICT(account_id,habit_id,day) DO UPDATE SET outcome=excluded.outcome",
                )
                .bind(account_id),
            };
            query
                .bind(id)
                .bind(&day)
                .bind(value)
                .execute(&mut *tx)
                .await?;
        }
        _ => return Err(invalid("outcome")),
    }
    let result = list(&mut tx, scope, &day).await?;
    tx.commit().await?;
    Ok(result)
}
