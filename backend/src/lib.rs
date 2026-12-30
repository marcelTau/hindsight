mod analytics;
mod events;
mod habits;
pub mod imports;
mod measurement_api;
pub mod measurements;
mod writing;

use axum::{
    Json, Router,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{Days, NaiveDate};
use serde_json::{Value, json};
use sqlx::{
    Row, SqliteConnection, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

pub async fn open(file: &std::path::Path) -> Result<SqlitePool, sqlx::Error> {
    // One writer, with read-modify-write edits serialized at the connection.
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(file)
                .create_if_missing(true),
        )
        .await?;
    let mut tx = pool.begin().await?;
    let migrations = [
        include_str!("../migrations/001_init.sql"),
        include_str!("../migrations/002_habits.sql"),
        include_str!("../migrations/003_writing.sql"),
        include_str!("../migrations/004_measurements.sql"),
        include_str!("../migrations/005_events.sql"),
        include_str!("../migrations/006_nutrition.sql"),
        include_str!("../migrations/007_latest_readings.sql"),
    ];
    let version = sqlx::query_scalar::<_, i64>("PRAGMA user_version")
        .fetch_one(&mut *tx)
        .await?;
    if !(0..=migrations.len() as i64).contains(&version) {
        return Err(sqlx::Error::Protocol("Unsupported journal version".into()));
    }
    for migration in &migrations[version as usize..] {
        sqlx::raw_sql(migration).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(pool)
}

pub fn router(pool: SqlitePool) -> Router {
    Router::new()
        .merge(analytics::routes())
        .merge(events::routes())
        .merge(habits::routes())
        .merge(measurement_api::routes())
        .merge(writing::routes())
        .route("/api/v1/days/{day}", get(read).patch(edit))
        .route("/api/v1/comparisons/steps", get(compare))
        .with_state(pool)
}

struct Error(StatusCode, String, &'static str);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(json!({"error":{"field":self.1,"code":self.2}})),
        )
            .into_response()
    }
}
impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server".into(),
            "storage_error",
        )
    }
}
fn invalid(field: &str) -> Error {
    Error(
        StatusCode::UNPROCESSABLE_ENTITY,
        field.into(),
        "invalid_value",
    )
}
fn date(value: &str, field: &str) -> Result<NaiveDate, Error> {
    value
        .parse::<NaiveDate>()
        .ok()
        .filter(|d| value.len() == 10 && !value.starts_with("0000") && d.to_string() == value)
        .ok_or_else(|| invalid(field))
}

fn requested_range(uri: &Uri) -> Result<(NaiveDate, NaiveDate), Error> {
    const MAX_DAYS: i64 = 3660;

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

type Reply = Result<Json<Value>, Error>;

async fn load(db: &mut SqliteConnection, day: &str) -> Reply {
    let (tags, reflections) = writing::load(db, day).await?;
    let row = sqlx::query(
        "SELECT note,happiness,total,unit,source,observed_at
        FROM (SELECT ? AS day) LEFT JOIN days USING(day) LEFT JOIN steps USING(day)",
    )
    .bind(day)
    .fetch_one(db)
    .await?;
    let steps = row.try_get::<Option<i32>, _>("total")?.map(|total| {
        json!({
            "total":total,"unit":row.get::<String,_>("unit"),"source":row.get::<String,_>("source"),
            "observed_at":row.get::<Option<String>,_>("observed_at")
        })
    });
    Ok(Json(
        json!({"day":day,"tags":tags,"reflections":reflections,"note":row.try_get::<Option<String>,_>("note")?,
        "happiness":row.try_get::<Option<i32>,_>("happiness")?,"steps":steps}),
    ))
}

async fn read(State(pool): State<SqlitePool>, Path(day): Path<String>) -> Reply {
    date(&day, "day")?;
    let mut conn = pool.acquire().await?;
    load(&mut conn, &day).await
}

async fn edit(
    State(pool): State<SqlitePool>,
    Path(day): Path<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Reply {
    date(&day, "day")?;
    let Json(body) =
        body.map_err(|_| Error(StatusCode::BAD_REQUEST, "body".into(), "invalid_request"))?;
    let fields = body.as_object().ok_or_else(|| invalid("body"))?;
    if fields.is_empty() {
        return Err(Error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "body".into(),
            "invalid_request",
        ));
    }
    for (key, value) in fields {
        let valid = match key.as_str() {
            "note" => value.is_null() || value.is_string(),
            "tags" | "reflections" => value.is_array(),
            "happiness" => value.is_null() || value.as_i64().is_some_and(|n| (1..=10).contains(&n)),
            "steps" => {
                value.is_null()
                    || value
                        .as_i64()
                        .is_some_and(|n| (0..=i32::MAX.into()).contains(&n))
            }
            _ => false,
        };
        if !valid {
            return Err(invalid(key));
        }
    }
    let mut tx = pool.begin().await?;
    if fields.contains_key("note") || fields.contains_key("happiness") {
        sqlx::query(
            "INSERT INTO days(day,note,happiness) VALUES(?,?,?)
            ON CONFLICT(day) DO UPDATE SET
            note=CASE WHEN ? THEN excluded.note ELSE days.note END,
            happiness=CASE WHEN ? THEN excluded.happiness ELSE days.happiness END",
        )
        .bind(&day)
        .bind(
            body["note"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        )
        .bind(body["happiness"].as_i64())
        .bind(fields.contains_key("note"))
        .bind(fields.contains_key("happiness"))
        .execute(&mut *tx)
        .await?;
    }
    if let Some(steps) = fields.get("steps") {
        measurements::manual_total(&mut tx, &day, "steps", steps.as_i64()).await?;
    }
    writing::edit(&mut tx, &day, &body).await?;
    let result = load(&mut tx, &day).await?;
    tx.commit().await?;
    Ok(result)
}

#[derive(Default)]
struct Group {
    dates: Vec<String>,
    sum: usize,
}
impl Group {
    fn add(&mut self, day: &str, score: i32) {
        self.dates.push(day.to_owned());
        self.sum += score as usize;
    }

    fn summary(&self) -> Value {
        let n = self.dates.len();
        let mean = (n > 0).then(|| ((self.sum * 10 + n / 2) / n) as f64 / 10.);
        json!({"dates":self.dates,"count":n,"mean":mean})
    }
}

fn week_dates(start: NaiveDate) -> Result<Vec<String>, Error> {
    (0..7)
        .map(|offset| {
            start
                .checked_add_days(Days::new(offset))
                .map(|d| d.to_string())
                .filter(|day| day.len() == 10)
                .ok_or_else(|| invalid("start"))
        })
        .collect()
}

async fn compare(
    State(pool): State<SqlitePool>,
    Query(params): Query<Vec<(String, String)>>,
) -> Reply {
    let mut start = None;
    let mut threshold = None;
    for (key, value) in params {
        match key.as_str() {
            "start" if start.is_none() => start = Some(date(&value, "start")?),
            "threshold" if threshold.is_none() && value.bytes().all(|b| b.is_ascii_digit()) => {
                threshold = Some(value.parse::<i32>().map_err(|_| invalid("threshold"))?)
            }
            _ => return Err(invalid(&key)),
        }
    }
    let start = start.ok_or_else(|| invalid("start"))?;
    let threshold = threshold.ok_or_else(|| invalid("threshold"))?;
    let mut days = Vec::new();
    let mut above = Group::default();
    let mut below = Group::default();
    let mut excluded = Vec::new();
    let mut tx = pool.begin().await?;
    for day in week_dates(start)? {
        let (score, total): (Option<i32>, Option<i32>) = sqlx::query_as(
            "SELECT happiness, total
             FROM (SELECT ? AS day) LEFT JOIN days USING(day) LEFT JOIN steps USING(day)",
        )
        .bind(&day)
        .fetch_one(&mut *tx)
        .await?;
        days.push(json!({"day":day,"happiness":score,"steps":total}));
        if let (Some(score), Some(total)) = (score, total) {
            let group = if total >= threshold {
                &mut above
            } else {
                &mut below
            };
            group.add(&day, score);
        } else {
            excluded.push(day);
        }
    }
    tx.commit().await?;
    Ok(Json(
        json!({"start":start.to_string(),"threshold":threshold,"days":days,
        "at_or_above":above.summary(),"below":below.summary(),
        "excluded":{"count":excluded.len(),"dates":excluded}}),
    ))
}
