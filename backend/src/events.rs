use axum::{
    Json, Router,
    extract::{Path, rejection::JsonRejection},
    http::{StatusCode, Uri},
    routing::{get, patch},
};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::{Row, sqlite::SqliteRow};

use crate::{
    Error, Reply, date, invalid,
    journal_access::{Journal, JournalContext, Scope},
    requested_range,
};

pub(super) fn routes() -> Router<Journal> {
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

async fn list(context: JournalContext, uri: Uri) -> Reply {
    let (start, end) = requested_range(&uri)?;
    let start = start.to_string();
    let end = end.to_string();
    let (mut tx, scope) = context.read().await?;
    let query = match scope {
        Scope::Legacy => sqlx::query(
            "SELECT id, kind, label, start_day, end_day FROM events
             WHERE start_day <= ?2 AND (
                end_day >= ?1 OR (end_day IS NULL AND (kind = 'period' OR start_day >= ?1))
             ) ORDER BY start_day, id",
        ),
        Scope::Household(account_id) => sqlx::query(
            "SELECT id, kind, label, start_day, end_day FROM events
             WHERE account_id = ?1 AND start_day <= ?3 AND (
                end_day >= ?2 OR (end_day IS NULL AND (kind = 'period' OR start_day >= ?2))
             ) ORDER BY start_day, id",
        )
        .bind(account_id),
    };
    let events = query
        .bind(&start)
        .bind(&end)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(Event::from_row)
        .collect::<Result<Vec<_>, _>>()?;
    tx.commit().await?;
    Ok(Json(json!({"start": start, "end": end, "events": events})))
}

async fn create(context: JournalContext, body: Body) -> Result<(StatusCode, Json<Event>), Error> {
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

    let (mut tx, scope) = context.write().await?;
    let query = match scope {
        Scope::Legacy => sqlx::query(
            "INSERT INTO events(kind, label, start_day, end_day) VALUES(?, ?, ?, ?)
             RETURNING id, kind, label, start_day, end_day",
        ),
        Scope::Household(account_id) => sqlx::query(
            "INSERT INTO events(account_id, kind, label, start_day, end_day) VALUES(?, ?, ?, ?, ?)
             RETURNING id, kind, label, start_day, end_day",
        )
        .bind(account_id),
    };
    let row = query
        .bind(kind)
        .bind(label)
        .bind(start)
        .bind(end)
        .fetch_one(&mut *tx)
        .await?;
    let event = Event::from_row(row)?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(event)))
}

async fn update(
    context: JournalContext,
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

    let (mut tx, scope) = context.write().await?;
    let query = match scope {
        Scope::Legacy => sqlx::query_as("SELECT kind, start_day, end_day FROM events WHERE id = ?"),
        Scope::Household(account_id) => sqlx::query_as(
            "SELECT kind, start_day, end_day FROM events WHERE account_id = ? AND id = ?",
        )
        .bind(account_id),
    };
    let (kind, old_start, old_end): (String, String, Option<String>) = query
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(not_found)?;
    let start = start.unwrap_or(&old_start);
    let end = end.unwrap_or(old_end.as_deref());
    check_bounds(&kind, start, end)?;
    let query = match scope {
        Scope::Legacy => sqlx::query(
            "UPDATE events SET label = coalesce(?, label), start_day = ?, end_day = ?
             WHERE id = ? RETURNING id, kind, label, start_day, end_day",
        ),
        Scope::Household(account_id) => sqlx::query(
            "UPDATE events SET label = coalesce(?2, label), start_day = ?3, end_day = ?4
             WHERE account_id = ?1 AND id = ?5 RETURNING id, kind, label, start_day, end_day",
        )
        .bind(account_id),
    };
    let row = query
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

async fn remove(context: JournalContext, Path(id): Path<String>) -> Result<StatusCode, Error> {
    let id = event_id(&id)?;
    let (mut tx, scope) = context.write().await?;
    let query = match scope {
        Scope::Legacy => sqlx::query("DELETE FROM events WHERE id = ?"),
        Scope::Household(account_id) => {
            sqlx::query("DELETE FROM events WHERE account_id = ? AND id = ?").bind(account_id)
        }
    };
    let removed = query.bind(id).execute(&mut *tx).await?;
    if removed.rows_affected() == 0 {
        return Err(not_found());
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
