use super::*;
use std::collections::HashSet;

pub(super) fn routes() -> Router<SqlitePool> {
    Router::new()
        .route("/api/v1/writing", get(choices))
        .route("/api/v1/questions", axum::routing::post(create))
        .route("/api/v1/questions/{id}", get(history).patch(update))
}

async fn choices(State(pool): State<SqlitePool>) -> Reply {
    let mut db = pool.acquire().await?;
    let tags: Vec<String> = sqlx::query_scalar("SELECT name FROM tags ORDER BY key")
        .fetch_all(&mut *db)
        .await?;
    let rows: Vec<(i64, String, bool)> =
        sqlx::query_as("SELECT id,wording,archived FROM questions ORDER BY id")
            .fetch_all(&mut *db)
            .await?;
    let questions: Vec<_> = rows
        .into_iter()
        .map(|(id, wording, archived)| json!({ "id":id,"wording":wording,"archived":archived }))
        .collect();
    Ok(Json(json!({"tags":tags,"questions":questions})))
}

fn text<'a>(value: &'a Value, field: &str) -> Result<&'a str, Error> {
    value
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.contains('\0'))
        .ok_or_else(|| invalid(field))
}

fn question_text(body: &Value) -> Result<&str, Error> {
    if body.as_object().is_none_or(|fields| fields.len() != 1) {
        return Err(invalid("body"));
    }
    text(&body["wording"], "wording")
}

async fn remember(db: &mut SqliteConnection, id: i64) -> Reply {
    sqlx::query(
        "INSERT OR IGNORE INTO question_wordings SELECT id, wording FROM questions WHERE id=?",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(Json(json!({"id":id})))
}

async fn create(State(pool): State<SqlitePool>, Json(body): Json<Value>) -> Reply {
    let wording = question_text(&body)?;
    let mut tx = pool.begin().await?;
    let id = sqlx::query("INSERT INTO questions(wording) VALUES (?)")
        .bind(wording)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
    let result = remember(&mut tx, id).await?;
    tx.commit().await?;
    Ok(result)
}

async fn update(
    State(pool): State<SqlitePool>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Reply {
    let (wording, archive) = if body == json!({"archived":true}) {
        (None, true)
    } else {
        let wording = question_text(&body)?;
        (Some(wording), false)
    };
    let mut tx = pool.begin().await?;
    let result = sqlx::query(
        "UPDATE questions SET wording=coalesce(?,wording), archived=? WHERE id=? AND archived=0",
    )
    .bind(wording)
    .bind(archive)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        return Err(invalid("question"));
    }
    let result = remember(&mut tx, id).await?;
    tx.commit().await?;
    Ok(result)
}

async fn history(State(pool): State<SqlitePool>, Path(id): Path<i64>) -> Reply {
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT day,wording,answer FROM reflections WHERE question=? ORDER BY day")
            .bind(id)
            .fetch_all(&pool)
            .await?;
    let answers: Vec<_> = rows
        .into_iter()
        .map(|(day, wording, answer)| json!({"day":day,"wording":wording,"answer":answer}))
        .collect();
    Ok(Json(json!(answers)))
}

pub(super) async fn load(
    db: &mut SqliteConnection,
    day: &str,
) -> Result<(Vec<String>, Vec<Value>), Error> {
    let tags = sqlx::query_scalar(
        "SELECT name FROM day_tags JOIN tags ON tag=key WHERE day=? ORDER BY key",
    )
    .bind(day)
    .fetch_all(&mut *db)
    .await?;
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT question,wording,answer FROM reflections WHERE day=? ORDER BY question",
    )
    .bind(day)
    .fetch_all(db)
    .await?;
    let answers = rows
        .into_iter()
        .map(|(id, wording, answer)| json!({"id":id,"wording":wording,"answer":answer}))
        .collect();
    Ok((tags, answers))
}

pub(super) async fn edit(db: &mut SqliteConnection, day: &str, body: &Value) -> Result<(), Error> {
    if let Some(tags) = body["tags"].as_array() {
        sqlx::query("DELETE FROM day_tags WHERE day=?")
            .bind(day)
            .execute(&mut *db)
            .await?;
        let mut seen = HashSet::new();
        for tag in tags {
            let name = text(tag, "tags")?;
            let key = name.to_lowercase();
            if !seen.insert(key.clone()) {
                return Err(invalid("tags"));
            }
            sqlx::query("INSERT OR IGNORE INTO tags(key,name) VALUES (?,?)")
                .bind(&key)
                .bind(name)
                .execute(&mut *db)
                .await?;
            sqlx::query("INSERT INTO day_tags(day,tag) VALUES (?,?)")
                .bind(day)
                .bind(key)
                .execute(&mut *db)
                .await?;
        }
    }
    let mut seen = HashSet::new();
    for item in body["reflections"].as_array().into_iter().flatten() {
        let id = item["id"].as_i64().ok_or_else(|| invalid("reflections"))?;
        if !seen.insert(id) {
            return Err(invalid("reflections"));
        }
        if item.get("answer") == Some(&Value::Null) {
            sqlx::query("DELETE FROM reflections WHERE question=? AND day=?")
                .bind(id)
                .bind(day)
                .execute(&mut *db)
                .await?;
            continue;
        }
        let answer = text(&item["answer"], "reflections")?;
        let wording = text(&item["wording"], "reflections")?;
        // Never relabel a saved answer, including corrections after archival.
        let result = sqlx::query(
            "INSERT INTO reflections(day,question,wording,answer)
            SELECT ?,question,wording,? FROM question_wordings WHERE question=? AND wording=?
            ON CONFLICT(question,day) DO UPDATE SET answer=excluded.answer
            WHERE reflections.wording=excluded.wording",
        )
        .bind(day)
        .bind(answer)
        .bind(id)
        .bind(wording)
        .execute(&mut *db)
        .await?;
        if result.rows_affected() == 0 {
            return Err(invalid("reflections"));
        }
    }
    Ok(())
}
