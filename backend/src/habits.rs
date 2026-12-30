use super::{Error, Group, Reply, date, invalid, week_dates};
use axum::{
    Json, Router,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::StatusCode,
    routing::{get, patch, put},
};
use serde_json::{Value, json};
use sqlx::{Row, SqliteConnection, SqlitePool, sqlite::SqliteRow};

pub(super) fn routes() -> Router<SqlitePool> {
    Router::new()
        .route("/api/v1/habits", get(week).post(create))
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

async fn create(State(pool): State<SqlitePool>, body: Body) -> Reply {
    let body = fields(body, &["name", "start_day"])?;
    let start = body["start_day"]
        .as_str()
        .ok_or_else(|| invalid("start_day"))?;
    date(start, "start_day")?;
    let row = sqlx::query("INSERT INTO habits(name,start_day) VALUES(?,?) RETURNING *")
        .bind(name(&body["name"])?)
        .bind(start)
        .fetch_one(&pool)
        .await?;
    Ok(Json(definition(&row)?))
}

async fn period(db: &mut SqliteConnection, id: i64) -> Result<(String, Option<String>), Error> {
    sqlx::query_as("SELECT start_day,end_day FROM habits WHERE id=?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| Error(StatusCode::NOT_FOUND, "id".into(), "not_found"))
}

async fn update(State(pool): State<SqlitePool>, Path(id): Path<String>, body: Body) -> Reply {
    let id = id.parse::<i64>().map_err(|_| invalid("id"))?;
    let body = fields(body, &["name", "start_day", "end_day"])?;
    let rename = body.get("name").map(name).transpose()?;
    let mut tx = pool.begin().await?;
    let (original, archived) = period(&mut tx, id).await?;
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
        let later: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM habit_outcomes WHERE habit_id=? AND day>?)",
        )
        .bind(id)
        .bind(day)
        .fetch_one(&mut *tx)
        .await?;
        if later || archived.is_some_and(|existing| existing != day) {
            return Err(Error(
                StatusCode::CONFLICT,
                "end_day".into(),
                "archive_conflict",
            ));
        }
        end = Some(day);
    }
    let row = sqlx::query(
        "UPDATE habits SET name=coalesce(?,name), start_day=?, end_day=coalesce(?,end_day)
        WHERE id=? RETURNING *",
    )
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

async fn list(db: &mut SqliteConnection, day: &str) -> Reply {
    let rows = sqlx::query(
        "SELECT h.*, ?1 >= start_day AND (end_day IS NULL OR ?1 <= end_day) AS active, outcome
         FROM habits h LEFT JOIN habit_outcomes o ON h.id=o.habit_id AND o.day=?1
         ORDER BY h.id",
    )
    .bind(day)
    .fetch_all(db)
    .await?;
    let mut habits = Vec::new();
    for row in rows {
        let mut item = definition(&row)?;
        item["active"] = json!(row.try_get::<bool, _>("active")?);
        item["outcome"] = json!(row.try_get::<Option<String>, _>("outcome")?);
        habits.push(item);
    }
    Ok(Json(json!({"day":day,"habits":habits})))
}

async fn read(State(pool): State<SqlitePool>, Path(day): Path<String>) -> Reply {
    date(&day, "day")?;
    let mut conn = pool.acquire().await?;
    list(&mut conn, &day).await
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

async fn week(
    State(pool): State<SqlitePool>,
    Query(params): Query<Vec<(String, String)>>,
) -> Reply {
    let dates = requested_week(&params)?;
    // Return only habits overlapping this week, even when none of their boxes are checked.
    let rows = sqlx::query(
        "SELECT h.*, o.day FROM habits h
         LEFT JOIN habit_outcomes o ON h.id=o.habit_id AND o.outcome='completed'
             AND o.day BETWEEN ?1 AND ?2
         WHERE h.start_day<=?2 AND (h.end_day IS NULL OR h.end_day>=?1)
         ORDER BY h.id, o.day",
    )
    .bind(&dates[0])
    .bind(&dates[6])
    .fetch_all(&pool)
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
    Ok(Json(json!({"habits":habits})))
}

async fn compare(
    State(pool): State<SqlitePool>,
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
    let mut tx = pool.begin().await?;
    let (first, last) = period(&mut tx, id).await?;
    for day in dates {
        let (score, outcome): (Option<i32>, Option<String>) = sqlx::query_as(
            "SELECT happiness, outcome FROM (SELECT ?1 AS day) d
             LEFT JOIN days USING(day)
             LEFT JOIN habit_outcomes o ON o.day=d.day AND o.habit_id=?2",
        )
        .bind(&day)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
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
    State(pool): State<SqlitePool>,
    Path((day, id)): Path<(String, String)>,
    body: Body,
) -> Reply {
    date(&day, "day")?;
    let id = id.parse::<i64>().map_err(|_| invalid("id"))?;
    let body = fields(body, &["outcome"])?;
    let mut tx = pool.begin().await?;
    let (start, end) = period(&mut tx, id).await?;
    if day < start || end.is_some_and(|last| day > last) {
        return Err(invalid("day"));
    }
    match &body["outcome"] {
        Value::Null => {
            sqlx::query("DELETE FROM habit_outcomes WHERE habit_id=? AND day=?")
                .bind(id)
                .bind(&day)
                .execute(&mut *tx)
                .await?;
        }
        Value::String(value) if matches!(value.as_str(), "completed" | "skipped") => {
            sqlx::query(
                "INSERT INTO habit_outcomes(habit_id,day,outcome) VALUES(?,?,?)
                ON CONFLICT(habit_id,day) DO UPDATE SET outcome=excluded.outcome",
            )
            .bind(id)
            .bind(&day)
            .bind(value)
            .execute(&mut *tx)
            .await?;
        }
        _ => return Err(invalid("outcome")),
    }
    let result = list(&mut tx, &day).await?;
    tx.commit().await?;
    Ok(result)
}
