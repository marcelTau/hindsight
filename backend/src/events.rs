use axum::{
    Json, Router,
    extract::{Path, State, rejection::JsonRejection},
    http::{StatusCode, Uri},
    routing::{get, patch},
};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::{Row, SqlitePool, sqlite::SqliteRow};

use crate::{Error, Reply, date, invalid, requested_range};

pub(super) fn routes() -> Router<SqlitePool> {
    Router::new()
        .route("/api/v1/events", get(list).post(create))
        .route("/api/v1/events/{id}", patch(update).delete(remove))
}

#[derive(Serialize)]
struct Event {
    id: i64,
    kind: String,
    label: String,
    start_day: String,
    end_day: Option<String>,
}

impl Event {
    fn from_row(row: SqliteRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            kind: row.try_get("kind")?,
            label: row.try_get("label")?,
            start_day: row.try_get("start_day")?,
            end_day: row.try_get("end_day")?,
        })
    }
}

type Body = Result<Json<Value>, JsonRejection>;

fn fields(body: Body, allowed: &[&str]) -> Result<Map<String, Value>, Error> {
    let Json(body) =
        body.map_err(|_| Error(StatusCode::BAD_REQUEST, "body".into(), "invalid_request"))?;
    let Value::Object(fields) = body else {
        return Err(invalid("body"));
    };
    if fields.is_empty() {
        return Err(invalid("body"));
    }
    for field in fields.keys() {
        if !allowed.contains(&field.as_str()) {
            return Err(invalid(field));
        }
    }
    Ok(fields)
}

fn label(value: &Value) -> Result<&str, Error> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0') && s.chars().count() <= 200)
        .ok_or_else(|| invalid("label"))
}

fn day<'a>(value: &'a Value, field: &str) -> Result<&'a str, Error> {
    let day = value.as_str().ok_or_else(|| invalid(field))?;
    date(day, field)?;
    Ok(day)
}

fn end_day(value: &Value) -> Result<Option<&str>, Error> {
    if value.is_null() {
        Ok(None)
    } else {
        day(value, "end_day").map(Some)
    }
}

fn check_bounds(kind: &str, start: &str, end: Option<&str>) -> Result<(), Error> {
    if end.is_some_and(|end| kind == "event" || end < start) {
        return Err(invalid("end_day"));
    }
    Ok(())
}

fn event_id(id: &str) -> Result<i64, Error> {
    id.parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid("id"))
}

fn not_found() -> Error {
    Error(StatusCode::NOT_FOUND, "id".into(), "not_found")
}

async fn list(State(pool): State<SqlitePool>, uri: Uri) -> Reply {
    let (start, end) = requested_range(&uri)?;
    let start = start.to_string();
    let end = end.to_string();
    let events = sqlx::query(
        "SELECT id, kind, label, start_day, end_day FROM events
         WHERE start_day <= ?2 AND (
            end_day >= ?1 OR (end_day IS NULL AND (kind = 'period' OR start_day >= ?1))
         ) ORDER BY start_day, id",
    )
    .bind(&start)
    .bind(&end)
    .fetch_all(&pool)
    .await?
    .into_iter()
    .map(Event::from_row)
    .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"start": start, "end": end, "events": events})))
}

async fn create(
    State(pool): State<SqlitePool>,
    body: Body,
) -> Result<(StatusCode, Json<Event>), Error> {
    let fields = fields(body, &["kind", "label", "start_day", "end_day"])?;
    let kind = fields
        .get("kind")
        .and_then(Value::as_str)
        .filter(|kind| matches!(*kind, "event" | "period"))
        .ok_or_else(|| invalid("kind"))?;
    let label = label(fields.get("label").ok_or_else(|| invalid("label"))?)?;
    let start = day(
        fields
            .get("start_day")
            .ok_or_else(|| invalid("start_day"))?,
        "start_day",
    )?;
    let end = fields.get("end_day").map(end_day).transpose()?.flatten();
    check_bounds(kind, start, end)?;

    let row = sqlx::query(
        "INSERT INTO events(kind, label, start_day, end_day) VALUES(?, ?, ?, ?)
         RETURNING id, kind, label, start_day, end_day",
    )
    .bind(kind)
    .bind(label)
    .bind(start)
    .bind(end)
    .fetch_one(&pool)
    .await?;
    Ok((StatusCode::CREATED, Json(Event::from_row(row)?)))
}

async fn update(
    State(pool): State<SqlitePool>,
    Path(id): Path<String>,
    body: Body,
) -> Result<Json<Event>, Error> {
    let id = event_id(&id)?;
    let fields = fields(body, &["label", "start_day", "end_day"])?;
    let label = fields.get("label").map(label).transpose()?;
    let start = fields
        .get("start_day")
        .map(|v| day(v, "start_day"))
        .transpose()?;
    let end = fields.get("end_day").map(end_day).transpose()?;

    let mut tx = pool.begin().await?;
    let (kind, old_start, old_end): (String, String, Option<String>) =
        sqlx::query_as("SELECT kind, start_day, end_day FROM events WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(not_found)?;
    let start = start.unwrap_or(&old_start);
    let end = end.unwrap_or(old_end.as_deref());
    check_bounds(&kind, start, end)?;
    let row = sqlx::query(
        "UPDATE events SET label = coalesce(?, label), start_day = ?, end_day = ? WHERE id = ?
         RETURNING id, kind, label, start_day, end_day",
    )
    .bind(label)
    .bind(start)
    .bind(end)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let event = Event::from_row(row)?;
    tx.commit().await?;
    Ok(Json(event))
}

async fn remove(
    State(pool): State<SqlitePool>,
    Path(id): Path<String>,
) -> Result<StatusCode, Error> {
    let removed = sqlx::query("DELETE FROM events WHERE id = ?")
        .bind(event_id(&id)?)
        .execute(&pool)
        .await?;
    if removed.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}
