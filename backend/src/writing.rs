use super::*;
use crate::journal_access::{Journal, JournalContext, Scope};
use std::collections::HashSet;

pub(super) fn routes() -> Router<Journal> {
    Router::new()
        .route("/api/v1/writing", get(choices))
        .route("/api/v1/questions", axum::routing::post(create))
        .route("/api/v1/questions/{id}", get(history).patch(update))
}

async fn choices(context: JournalContext) -> Reply {
    let (mut tx, scope) = context.read().await?;
    let tags: Vec<String> = match scope {
        Scope::Legacy => sqlx::query_scalar("SELECT name FROM tags ORDER BY key"),
        Scope::Household(id) => {
            sqlx::query_scalar("SELECT name FROM tags WHERE account_id=? ORDER BY key").bind(id)
        }
    }
    .fetch_all(&mut *tx)
    .await?;
    let rows: Vec<(i64, String, bool)> = match scope {
        Scope::Legacy => sqlx::query_as("SELECT id,wording,archived FROM questions ORDER BY id"),
        Scope::Household(id) => sqlx::query_as(
            "SELECT id,wording,archived FROM questions WHERE account_id=? ORDER BY id",
        )
        .bind(id),
    }
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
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

async fn remember(db: &mut SqliteConnection, scope: Scope, id: i64) -> Reply {
    match scope {
        Scope::Legacy => sqlx::query(
            "INSERT OR IGNORE INTO question_wordings(question,wording)
             SELECT id,wording FROM questions WHERE id=?",
        ),
        Scope::Household(account) => sqlx::query(
            "INSERT INTO question_wordings(account_id,question,wording)
             SELECT account_id,id,wording FROM questions WHERE account_id=? AND id=?
             ON CONFLICT(account_id,question,wording) DO NOTHING",
        )
        .bind(account),
    }
    .bind(id)
    .execute(db)
    .await?;
    Ok(Json(json!({"id":id})))
}

async fn create(context: JournalContext, Json(body): Json<Value>) -> Reply {
    let wording = question_text(&body)?;
    let (mut tx, scope) = context.write().await?;
    let id = match scope {
        Scope::Legacy => sqlx::query("INSERT INTO questions(wording) VALUES (?)"),
        Scope::Household(account) => {
            sqlx::query("INSERT INTO questions(account_id,wording) VALUES (?,?)").bind(account)
        }
    }
    .bind(wording)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    let result = remember(&mut tx, scope, id).await?;
    tx.commit().await?;
    Ok(result)
}

async fn update(context: JournalContext, Path(id): Path<i64>, Json(body): Json<Value>) -> Reply {
    let (wording, archive) = if body == json!({"archived":true}) {
        (None, true)
    } else {
        let wording = question_text(&body)?;
        (Some(wording), false)
    };
    let (mut tx, scope) = context.write().await?;
    let result = match scope {
        Scope::Legacy => sqlx::query(
            "UPDATE questions SET wording=coalesce(?,wording), archived=? WHERE id=? AND archived=0",
        )
        .bind(wording)
        .bind(archive)
        .bind(id),
        Scope::Household(account) => sqlx::query(
            "UPDATE questions SET wording=coalesce(?,wording), archived=?
             WHERE id=? AND archived=0 AND account_id=?",
        )
        .bind(wording)
        .bind(archive)
        .bind(id)
        .bind(account),
    }
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        return Err(invalid("question"));
    }
    let result = remember(&mut tx, scope, id).await?;
    tx.commit().await?;
    Ok(result)
}

async fn history(context: JournalContext, Path(id): Path<i64>) -> Reply {
    let (mut tx, scope) = context.read().await?;
    let rows: Vec<(String, String, String)> = match scope {
        Scope::Legacy => sqlx::query_as(
            "SELECT day,wording,answer FROM reflections WHERE question=? ORDER BY day",
        ),
        Scope::Household(account) => sqlx::query_as(
            "SELECT day,wording,answer FROM reflections WHERE account_id=? AND question=? ORDER BY day",
        )
        .bind(account),
    }
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let answers: Vec<_> = rows
        .into_iter()
        .map(|(day, wording, answer)| json!({"day":day,"wording":wording,"answer":answer}))
        .collect();
    Ok(Json(json!(answers)))
}

pub(super) async fn load(
    db: &mut SqliteConnection,
    scope: Scope,
    day: &str,
) -> Result<(Vec<String>, Vec<Value>), Error> {
    let tags = match scope {
        Scope::Legacy => sqlx::query_scalar(
            "SELECT name FROM day_tags JOIN tags ON tag=key WHERE day=? ORDER BY key",
        ),
        Scope::Household(account) => sqlx::query_scalar(
            "SELECT tags.name FROM day_tags
             JOIN tags ON tags.account_id=day_tags.account_id AND tags.key=day_tags.tag
             WHERE day_tags.account_id=? AND day_tags.day=? ORDER BY tags.key",
        )
        .bind(account),
    }
    .bind(day)
    .fetch_all(&mut *db)
    .await?;
    let rows: Vec<(i64, String, String)> = match scope {
        Scope::Legacy => sqlx::query_as(
            "SELECT question,wording,answer FROM reflections WHERE day=? ORDER BY question",
        ),
        Scope::Household(account) => sqlx::query_as(
            "SELECT question,wording,answer FROM reflections
             WHERE account_id=? AND day=? ORDER BY question",
        )
        .bind(account),
    }
    .bind(day)
    .fetch_all(db)
    .await?;
    let answers = rows
        .into_iter()
        .map(|(id, wording, answer)| json!({"id":id,"wording":wording,"answer":answer}))
        .collect();
    Ok((tags, answers))
}

pub(super) async fn edit(
    db: &mut SqliteConnection,
    scope: Scope,
    day: &str,
    body: &Value,
) -> Result<(), Error> {
    if let Some(tags) = body["tags"].as_array() {
        match scope {
            Scope::Legacy => sqlx::query("DELETE FROM day_tags WHERE day=?"),
            Scope::Household(account) => {
                sqlx::query("DELETE FROM day_tags WHERE account_id=? AND day=?").bind(account)
            }
        }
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
            match scope {
                Scope::Legacy => sqlx::query("INSERT OR IGNORE INTO tags(key,name) VALUES (?,?)"),
                Scope::Household(account) => sqlx::query(
                    "INSERT INTO tags(account_id,key,name) VALUES (?,?,?)
                     ON CONFLICT(account_id,key) DO NOTHING",
                )
                .bind(account),
            }
            .bind(&key)
            .bind(name)
            .execute(&mut *db)
            .await?;
            match scope {
                Scope::Legacy => sqlx::query("INSERT INTO day_tags(day,tag) VALUES (?,?)"),
                Scope::Household(account) => {
                    sqlx::query("INSERT INTO day_tags(account_id,day,tag) VALUES (?,?,?)")
                        .bind(account)
                }
            }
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
            match scope {
                Scope::Legacy => sqlx::query("DELETE FROM reflections WHERE question=? AND day=?"),
                Scope::Household(account) => sqlx::query(
                    "DELETE FROM reflections WHERE account_id=? AND question=? AND day=?",
                )
                .bind(account),
            }
            .bind(id)
            .bind(day)
            .execute(&mut *db)
            .await?;
            continue;
        }
        let answer = text(&item["answer"], "reflections")?;
        let wording = text(&item["wording"], "reflections")?;
        // Never relabel a saved answer, including corrections after archival.
        let result = match scope {
            Scope::Legacy => sqlx::query(
                "INSERT INTO reflections(day,question,wording,answer)
                 SELECT ?,question,wording,? FROM question_wordings WHERE question=? AND wording=?
                 ON CONFLICT(question,day) DO UPDATE SET answer=excluded.answer
                 WHERE reflections.wording=excluded.wording",
            )
            .bind(day)
            .bind(answer)
            .bind(id)
            .bind(wording),
            Scope::Household(account) => sqlx::query(
                "INSERT INTO reflections(account_id,day,question,wording,answer)
                 SELECT account_id,?,question,wording,? FROM question_wordings
                 WHERE account_id=? AND question=? AND wording=?
                 ON CONFLICT(account_id,question,day) DO UPDATE SET answer=excluded.answer
                 WHERE reflections.wording=excluded.wording",
            )
            .bind(day)
            .bind(answer)
            .bind(account)
            .bind(id)
            .bind(wording),
        }
        .execute(&mut *db)
        .await?;
        if result.rows_affected() == 0 {
            return Err(invalid("reflections"));
        }
    }
    Ok(())
}
