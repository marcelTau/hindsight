//! Authentication for the opt-in loopback preview. No journal routes.
use crate::{
    account_lifecycle::{self, Action},
    owner_adoption::canonical_login,
    owner_enrollment::{make_verifier, prepared_options, valid_new_password},
};
use argon2::{
    Argon2,
    password_hash::{PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{ConnectOptions, Connection, SqliteConnection};
use std::{
    collections::HashMap,
    fmt::Write,
    path::Path,
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex, Semaphore};
use tokio_rustls::rustls::crypto::ring;
use zeroize::Zeroizing;

const COOKIE: &str = "__Host-hindsight";
const BINDING: &str = "x-hindsight-session";
const IDLE_SECONDS: i64 = 30 * 60;
const MAX_SESSION_SECONDS: i64 = 12 * 60 * 60;
const RATE_WINDOW_SECONDS: i64 = 60;
const MAX_ATTEMPTS_PER_LOGIN: u8 = 6;
const MAX_ATTEMPTS_TOTAL: u8 = 24;
const VERIFIER_PREFIX: &str = "$argon2id$v=19$m=19456,t=2,p=1$";

#[derive(Clone, Copy)]
pub(crate) enum Preview {
    SignIn,
    Accounts,
}

impl Preview {
    fn manages_accounts(self) -> bool {
        matches!(self, Self::Accounts)
    }
}

struct AuthState {
    connection: Mutex<SqliteConnection>,
    origin: HeaderValue,
    dummy_verifier: String,
    workers: Arc<Semaphore>,
    started: Instant,
    started_at: i64,
    attempts: Mutex<Attempts>,
    preview: Preview,
}

#[derive(Default)]
struct Attempts {
    window: i64,
    total: u8,
    by_login: HashMap<String, u8>,
}

impl Attempts {
    fn accept(&mut self, now: i64, login: &str) -> bool {
        let window = now / RATE_WINDOW_SECONDS;
        if self.window != window {
            *self = Self {
                window,
                ..Self::default()
            };
        }
        if self.total >= MAX_ATTEMPTS_TOTAL {
            return false;
        }
        let attempts = self.by_login.entry(login.to_owned()).or_default();
        if *attempts >= MAX_ATTEMPTS_PER_LOGIN {
            return false;
        }
        self.total += 1;
        *attempts += 1;
        true
    }
}

pub(crate) fn wall_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

impl AuthState {
    fn now(&self) -> i64 {
        // Wall time counts suspension. Monotonic elapsed time supplies a
        // lower bound if the OS clock is set back after startup.
        wall_seconds().max(self.started_at + self.started.elapsed().as_secs() as i64)
    }

    fn check_origin(&self, headers: &HeaderMap) -> Result<(), StatusCode> {
        let origins = headers.get_all(header::ORIGIN);
        let mut origins = origins.iter();
        if origins.next() == Some(&self.origin) && origins.next().is_none() {
            Ok(())
        } else {
            Err(StatusCode::FORBIDDEN)
        }
    }

    async fn password_worker(
        &self,
        key: &str,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, StatusCode> {
        let worker = self
            .workers
            .clone()
            .try_acquire_owned()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        if self.attempts.lock().await.accept(self.now(), key) {
            Ok(worker)
        } else {
            Err(StatusCode::TOO_MANY_REQUESTS)
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    login: String,
    password: String,
}

#[derive(Serialize)]
struct Session {
    login: String,
    binding: String,
}

pub(crate) async fn router(
    directory: &Path,
    expected_instance: &str,
    origin: String,
    preview: Preview,
) -> Result<Router, &'static str> {
    Ok(routes(
        open(directory, expected_instance, origin, preview).await?,
    ))
}

fn routes(state: Arc<AuthState>) -> Router {
    let mut router = Router::new()
        .route("/auth/login", post(login))
        .route("/auth/session", get(session))
        .route("/auth/logout", post(logout));
    if state.preview.manages_accounts() {
        router = router
            .route("/auth/invite", post(redeem_invite))
            .route("/auth/reset", post(redeem_reset))
            .route("/auth/password", post(change_password));
    }
    router
        .layer(DefaultBodyLimit::max(8 * 1024))
        .with_state(state)
}

async fn open(
    directory: &Path,
    expected: &str,
    origin: String,
    preview: Preview,
) -> Result<Arc<AuthState>, &'static str> {
    let mut connection = prepared_options(directory, expected)?
        .read_only(!preview.manages_accounts())
        .pragma("temp_store", "MEMORY")
        .connect()
        .await
        .map_err(|_| "Cannot open prepared journal")?;
    let matched: bool = sqlx::query_scalar(
        "SELECT (SELECT user_version FROM pragma_user_version) = ?
            AND EXISTS(SELECT 1 FROM household_instance AS instance
                JOIN accounts AS owner ON owner.id = instance.owner_id
                WHERE instance.singleton = 1 AND instance.instance_id = ? AND owner.role = 'owner'
                  AND (? = 0 OR owner.state = 'active'))",
    )
    .bind(if preview.manages_accounts() { 9 } else { 8 })
    .bind(expected)
    .bind(preview.manages_accounts())
    .fetch_one(&mut connection)
    .await
    .map_err(|_| "Cannot verify prepared journal")?;
    if !matched {
        return Err("Prepared journal does not match the expected instance");
    }
    // Account operations can update credentials in the explicit accounts
    // preview. The TEMP table drops sessions on restart in both previews.
    sqlx::query(
        "CREATE TEMP TABLE preview_sessions (
            token_digest BLOB PRIMARY KEY NOT NULL,
            account_id INTEGER NOT NULL,
            revision INTEGER NOT NULL,
            binding TEXT NOT NULL,
            idle_until INTEGER NOT NULL,
            expires_at INTEGER NOT NULL
        ) STRICT",
    )
    .execute(&mut connection)
    .await
    .map_err(|_| "Cannot initialize preview sessions")?;
    let dummy_verifier = tokio::task::spawn_blocking(|| make_verifier(b"preview timing fixture"))
        .await
        .map_err(|_| "Cannot initialize password verification")??;
    Ok(Arc::new(AuthState {
        connection: Mutex::new(connection),
        origin: HeaderValue::from_str(&origin).map_err(|_| "Invalid preview origin")?,
        dummy_verifier,
        workers: Arc::new(Semaphore::new(2)),
        started: Instant::now(),
        started_at: wall_seconds(),
        attempts: Mutex::new(Attempts::default()),
        preview,
    }))
}

async fn login(
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    Json(credentials): Json<Credentials>,
) -> Result<Response, StatusCode> {
    let password = Zeroizing::new(credentials.password);
    state.check_origin(&headers)?;
    let canonical = canonical_login(&credentials.login);
    let key = canonical.as_deref().unwrap_or("");
    let worker = state.password_worker(key).await?;
    if password.len() > 1024 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let account: Option<(i64, i64, String)> = sqlx::query_as(
        "SELECT id, credential_revision, password_verifier
         FROM accounts WHERE login = ? AND state = 'active' AND password_verifier IS NOT NULL",
    )
    .bind(key)
    .fetch_optional(&mut *state.connection.lock().await)
    .await
    .map_err(db_error)?;
    let (account, candidate) = match account {
        Some((id, revision, verifier)) if verifier.starts_with(VERIFIER_PREFIX) => {
            (Some((id, revision)), verifier)
        }
        _ => (None, state.dummy_verifier.clone()),
    };
    let valid = tokio::task::spawn_blocking(move || {
        let _worker = worker;
        password_matches(&candidate, password.as_bytes())
    })
    .await
    .map_err(db_error)?;
    let (id, revision) = account.filter(|_| valid).ok_or(StatusCode::UNAUTHORIZED)?;
    let token = random_token()?;
    let binding = random_token()?;
    let now = state.now();
    let mut connection = state.connection.lock().await;
    let mut tx = connection.begin().await.map_err(db_error)?;
    sqlx::query("DELETE FROM temp.preview_sessions WHERE idle_until <= ? OR expires_at <= ?")
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    if let Some(old_token) = cookie(&headers) {
        sqlx::query("DELETE FROM temp.preview_sessions WHERE token_digest = ?")
            .bind(digest(old_token))
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    }
    let added = sqlx::query(
        "INSERT INTO temp.preview_sessions
         SELECT ?, id, credential_revision, ?, ?, ? FROM accounts
         WHERE id = ? AND state = 'active' AND credential_revision = ?",
    )
    .bind(digest(&token))
    .bind(&binding)
    .bind(now + IDLE_SECONDS)
    .bind(now + MAX_SESSION_SECONDS)
    .bind(id)
    .bind(revision)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    if added.rows_affected() != 1 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    tx.commit().await.map_err(db_error)?;
    let body = Session {
        login: key.to_owned(),
        binding,
    };
    Ok((
        [(
            header::SET_COOKIE,
            session_cookie(&token, MAX_SESSION_SECONDS),
        )],
        Json(body),
    )
        .into_response())
}

async fn session(
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Json<Session>, StatusCode> {
    let token = cookie(&headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let now = state.now();
    let session: Option<(String, String)> = sqlx::query_as(
        "SELECT accounts.login, sessions.binding FROM temp.preview_sessions AS sessions
         JOIN accounts ON accounts.id = sessions.account_id AND accounts.credential_revision = sessions.revision
         WHERE token_digest = ? AND idle_until > ? AND expires_at > ? AND accounts.state = 'active'",
    )
    .bind(digest(token)).bind(now).bind(now)
    .fetch_optional(&mut *state.connection.lock().await).await.map_err(db_error)?;
    session
        .map(|(login, binding)| Json(Session { login, binding }))
        .ok_or(StatusCode::UNAUTHORIZED)
}

async fn logout(
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    state.check_origin(&headers)?;
    let token = cookie(&headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let binding = session_binding(&headers)?;
    let removed =
        sqlx::query("DELETE FROM temp.preview_sessions WHERE token_digest = ? AND binding = ?")
            .bind(digest(token))
            .bind(binding)
            .execute(&mut *state.connection.lock().await)
            .await
            .map_err(db_error)?;
    if removed.rows_affected() != 1 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(signed_out())
}

fn signed_out() -> Response {
    (
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, session_cookie("", 0))],
    )
        .into_response()
}

fn session_binding(headers: &HeaderMap) -> Result<&str, StatusCode> {
    let mut bindings = headers.get_all(BINDING).iter();
    bindings
        .next()
        .and_then(|value| value.to_str().ok())
        .filter(|binding| valid_token(binding) && bindings.next().is_none())
        .ok_or(StatusCode::FORBIDDEN)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Redemption {
    code: String,
    password: String,
}

async fn redeem_invite(
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    Json(input): Json<Redemption>,
) -> Result<StatusCode, StatusCode> {
    redeem(state, headers, input, Action::Invite).await
}

async fn redeem_reset(
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    Json(input): Json<Redemption>,
) -> Result<StatusCode, StatusCode> {
    redeem(state, headers, input, Action::Reset).await
}

async fn redeem(
    state: Arc<AuthState>,
    headers: HeaderMap,
    input: Redemption,
    action: Action,
) -> Result<StatusCode, StatusCode> {
    let code = Zeroizing::new(input.code);
    let password = Zeroizing::new(input.password);
    state.check_origin(&headers)?;
    if !valid_token(&code) || !valid_new_password(&password) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let worker = state.password_worker(":redemption").await?;
    let token_digest = digest(&code);
    let verifier = tokio::task::spawn_blocking(move || {
        let _worker = worker;
        make_verifier(password.as_bytes())
    })
    .await
    .map_err(db_error)?
    .map_err(db_error)?;
    let mut connection = state.connection.lock().await;
    if account_lifecycle::redeem(
        &mut connection,
        action,
        token_digest,
        &verifier,
        state.now(),
    )
    .await
    .map_err(db_error)?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(StatusCode::BAD_REQUEST)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordChange {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    Json(input): Json<PasswordChange>,
) -> Result<Response, StatusCode> {
    let current = Zeroizing::new(input.current_password);
    let replacement = Zeroizing::new(input.new_password);
    state.check_origin(&headers)?;
    let token_digest = digest(cookie(&headers).ok_or(StatusCode::UNAUTHORIZED)?);
    let binding = session_binding(&headers)?;
    if current.len() > 1024 || !valid_new_password(&replacement) || *current == *replacement {
        return Err(StatusCode::BAD_REQUEST);
    }
    let now = state.now();
    let account: Option<(i64, i64, String, String)> = sqlx::query_as(
        "SELECT a.id, a.credential_revision, a.login, a.password_verifier
         FROM accounts AS a JOIN temp.preview_sessions AS s
            ON s.account_id = a.id AND s.revision = a.credential_revision
         WHERE s.token_digest = ? AND s.binding = ?
           AND s.idle_until > ? AND s.expires_at > ? AND a.state = 'active'",
    )
    .bind(&token_digest)
    .bind(binding)
    .bind(now)
    .bind(now)
    .fetch_optional(&mut *state.connection.lock().await)
    .await
    .map_err(db_error)?;
    let (id, revision, login, verifier) = account.ok_or(StatusCode::UNAUTHORIZED)?;
    let worker = state.password_worker(&login).await?;
    let changed = tokio::task::spawn_blocking(move || {
        let _worker = worker;
        password_matches(&verifier, current.as_bytes())
            .then(|| make_verifier(replacement.as_bytes()))
            .transpose()
    })
    .await
    .map_err(db_error)?
    .map_err(db_error)?
    .ok_or(StatusCode::UNAUTHORIZED)?;
    let mut connection = state.connection.lock().await;
    let mut tx = connection.begin().await.map_err(db_error)?;
    let now = state.now();
    let updated = sqlx::query(
        "UPDATE accounts SET password_verifier = ?, credential_revision = credential_revision + 1
         WHERE id = ? AND credential_revision = ? AND state = 'active'
           AND EXISTS(SELECT 1 FROM temp.preview_sessions AS s
               WHERE s.account_id = accounts.id AND s.revision = accounts.credential_revision
                 AND s.token_digest = ? AND s.binding = ? AND s.idle_until > ? AND s.expires_at > ?)",
    )
    .bind(changed)
    .bind(id)
    .bind(revision)
    .bind(&token_digest)
    .bind(binding)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    if updated.rows_affected() != 1 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    sqlx::query("DELETE FROM account_actions WHERE account_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query("DELETE FROM temp.preview_sessions WHERE account_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(signed_out())
}

fn password_matches(verifier: &str, password: &[u8]) -> bool {
    verifier.starts_with(VERIFIER_PREFIX)
        && PasswordHash::new(verifier)
            .is_ok_and(|hash| Argon2::default().verify_password(password, &hash).is_ok())
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    let mut found = None;
    for header in headers.get_all(header::COOKIE) {
        for field in header.to_str().ok()?.split(';') {
            if let Some((name, value)) = field.trim().split_once('=')
                && name == COOKIE
            {
                if found.is_some() || !valid_token(value) {
                    return None;
                }
                found = Some(value);
            }
        }
    }
    found
}

fn valid_token(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn random_token() -> Result<String, StatusCode> {
    let mut bytes = [0; 32];
    ring::default_provider()
        .secure_random
        .fill(&mut bytes)
        .map_err(db_error)?;
    let mut token = String::with_capacity(64);
    for byte in bytes {
        write!(token, "{byte:02x}").unwrap();
    }
    Ok(token)
}

pub(crate) fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn session_cookie(token: &str, lifetime: i64) -> String {
    format!("{COOKIE}={token}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={lifetime}")
}

fn db_error(_: impl std::fmt::Debug) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use serde_json::{Value, json};
    use std::fs;
    use tower::ServiceExt;

    const ORIGIN: &str = "https://127.0.0.1:12345";
    const PASSWORD: &str = "fixture passphrase for a paper kite";

    async fn login_request(
        app: &Router,
        origin: &str,
        name: &str,
        password: &str,
        old: &str,
    ) -> Response {
        app.clone()
            .oneshot(
                Request::post("/auth/login")
                    .header(header::ORIGIN, origin)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, old)
                    .body(Body::from(
                        json!({"login": name, "password": password}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn session_request(app: &Router, token: &str) -> Response {
        app.clone()
            .oneshot(
                Request::get("/auth/session")
                    .header(header::COOKIE, token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn logout_request(app: &Router, origin: &str, token: &str, binding: &str) -> Response {
        app.clone()
            .oneshot(
                Request::post("/auth/logout")
                    .header(header::ORIGIN, origin)
                    .header(header::COOKIE, token)
                    .header(BINDING, binding)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn account_request(
        app: &Router,
        path: &str,
        origin: &str,
        token: &str,
        binding: &str,
        body: Value,
    ) -> StatusCode {
        app.clone()
            .oneshot(
                Request::post(path)
                    .header(header::ORIGIN, origin)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, token)
                    .header(BINDING, binding)
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    async fn sign_in(app: &Router, name: &str, old: &str) -> (String, Value) {
        let response = login_request(app, ORIGIN, name, PASSWORD, old).await;
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with("__Host-hindsight="));
        assert!(cookie.ends_with("; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=43200"));
        let token = cookie.split_once(';').unwrap().0.to_owned();
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert!(body.get("token").is_none());
        (token, body)
    }

    #[tokio::test]
    async fn preview_sign_in_rotates_expires_and_revokes_sessions_without_writing_journal() {
        let tmp = tempfile::tempdir().unwrap();
        let backup = tmp.path().join("backup.sqlite");
        let legacy = hindsight::open(&backup).await.unwrap();
        sqlx::query("INSERT INTO days(day, note) VALUES ('2030-01-02', 'Paper kite')")
            .execute(&legacy)
            .await
            .unwrap();
        legacy.close().await;
        let destination = tmp.path().join("prepared");
        let instance = crate::owner_adoption::prepare(&backup, &destination, "owner")
            .await
            .unwrap();
        let path = destination.join("journal.sqlite");
        let verifier = make_verifier(PASSWORD.as_bytes()).unwrap();
        let mut db = prepared_options(&destination, &instance)
            .unwrap()
            .connect()
            .await
            .unwrap();
        sqlx::query("UPDATE accounts SET state = 'active', password_verifier = ?, credential_revision = 1 WHERE login = 'owner'")
            .bind(&verifier).execute(&mut db).await.unwrap();
        sqlx::query(
            "INSERT INTO accounts(login, account_key, role, state, password_verifier, credential_revision)
             VALUES ('member', 'synthetic-key', 'member', 'active', ?, 1)",
        )
        .bind(&verifier).execute(&mut db).await.unwrap();
        db.close().await.unwrap();
        let before = fs::read(&path).unwrap();
        let state = open(&destination, &instance, ORIGIN.to_owned(), Preview::SignIn)
            .await
            .unwrap();
        let app = routes(state.clone());

        assert_eq!(
            login_request(&app, "https://example.invalid", "owner", PASSWORD, "")
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            login_request(&app, ORIGIN, "unknown", PASSWORD, "")
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            login_request(&app, ORIGIN, "owner", "different fixture password", "")
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            session_request(&app, "").await.status(),
            StatusCode::UNAUTHORIZED
        );
        let (owner, owner_session) = sign_in(&app, "OWNER", "").await;
        assert_eq!(owner_session["login"], "owner");
        let idle_before: i64 = sqlx::query_scalar("SELECT idle_until FROM temp.preview_sessions")
            .fetch_one(&mut *state.connection.lock().await)
            .await
            .unwrap();
        let owner_view = session_request(&app, &owner).await;
        let owner_view = to_bytes(owner_view.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&owner_view).unwrap(),
            owner_session
        );
        let idle_after: i64 = sqlx::query_scalar("SELECT idle_until FROM temp.preview_sessions")
            .fetch_one(&mut *state.connection.lock().await)
            .await
            .unwrap();
        assert_eq!(idle_before, idle_after);

        let (member, member_session) = sign_in(&app, "member", &owner).await;
        assert_ne!(member, owner);
        assert_eq!(
            session_request(&app, &owner).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(member_session["login"], "member");
        let owner_binding = owner_session["binding"].as_str().unwrap();
        let member_binding = member_session["binding"].as_str().unwrap();
        assert_ne!(member_binding, owner_binding);
        assert_eq!(
            logout_request(&app, ORIGIN, &member, owner_binding)
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            logout_request(&app, "https://example.invalid", &member, member_binding)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            session_request(&app, &member).await.status(),
            StatusCode::OK
        );
        let logout = logout_request(&app, ORIGIN, &member, member_binding).await;
        assert_eq!(logout.status(), StatusCode::NO_CONTENT);
        assert!(
            logout.headers()[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .ends_with("; Max-Age=0")
        );
        assert_eq!(
            session_request(&app, &member).await.status(),
            StatusCode::UNAUTHORIZED
        );

        for column in ["idle_until", "expires_at"] {
            let (cookie, _) = sign_in(&app, "member", "").await;
            sqlx::query(&format!("UPDATE temp.preview_sessions SET {column} = 0"))
                .execute(&mut *state.connection.lock().await)
                .await
                .unwrap();
            assert_eq!(
                session_request(&app, &cookie).await.status(),
                StatusCode::UNAUTHORIZED
            );
        }
        let (cookie, _) = sign_in(&app, "owner", "").await;
        let restarted = router(&destination, &instance, ORIGIN.to_owned(), Preview::SignIn)
            .await
            .unwrap();
        assert_eq!(
            session_request(&restarted, &cookie).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(fs::read(path).unwrap(), before);

        let mut db = prepared_options(&destination, &instance)
            .unwrap()
            .connect()
            .await
            .unwrap();
        sqlx::query("UPDATE accounts SET credential_revision = 2 WHERE login = 'owner'")
            .execute(&mut db)
            .await
            .unwrap();
        assert_eq!(
            session_request(&app, &cookie).await.status(),
            StatusCode::UNAUTHORIZED
        );
        let (cookie, _) = sign_in(&app, "owner", "").await;
        sqlx::query(
            "UPDATE accounts SET state = 'disabled', credential_revision = 3 WHERE login = 'owner'",
        )
        .execute(&mut db)
        .await
        .unwrap();
        assert_eq!(
            session_request(&app, &cookie).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            login_request(&app, ORIGIN, "owner", PASSWORD, "")
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn login_budget_bounds_attempts_and_resets_on_next_window() {
        let mut attempts = Attempts::default();
        for _ in 0..MAX_ATTEMPTS_PER_LOGIN {
            assert!(attempts.accept(0, "owner"));
        }
        assert!(!attempts.accept(0, "owner"));
        for index in 0..MAX_ATTEMPTS_TOTAL - MAX_ATTEMPTS_PER_LOGIN {
            assert!(attempts.accept(0, &format!("different-{index}")));
        }
        assert!(!attempts.accept(0, "member"));
        assert!(attempts.accept(RATE_WINDOW_SECONDS, "owner"));
        assert_eq!(attempts.by_login.len(), 1);
    }

    #[tokio::test]
    async fn account_preview_enrolls_changes_resets_and_disables_only_the_intended_member() {
        use crate::account_lifecycle::{Operation, operate};

        let tmp = tempfile::tempdir().unwrap();
        let backup = tmp.path().join("backup.sqlite");
        let legacy = hindsight::open(&backup).await.unwrap();
        sqlx::query("INSERT INTO days(day, note) VALUES ('2030-01-02', 'Paper kite')")
            .execute(&legacy)
            .await
            .unwrap();
        legacy.close().await;
        let destination = tmp.path().join("prepared");
        let instance = crate::owner_adoption::prepare(&backup, &destination, "owner")
            .await
            .unwrap();
        let mut db = prepared_options(&destination, &instance)
            .unwrap()
            .connect()
            .await
            .unwrap();
        sqlx::query("UPDATE accounts SET state = 'active', password_verifier = ?, credential_revision = 1 WHERE login = 'owner'")
            .bind(make_verifier(PASSWORD.as_bytes()).unwrap())
            .execute(&mut db)
            .await
            .unwrap();
        db.close().await.unwrap();

        assert!(
            router(
                &destination,
                &instance,
                ORIGIN.to_owned(),
                Preview::Accounts
            )
            .await
            .is_err()
        );
        let invite = operate(&destination, &instance, "member", Operation::Invite)
            .await
            .unwrap()
            .unwrap();
        let app = router(
            &destination,
            &instance,
            ORIGIN.to_owned(),
            Preview::Accounts,
        )
        .await
        .unwrap();
        let (owner, _) = sign_in(&app, "owner", "").await;
        assert_eq!(
            login_request(&app, ORIGIN, "member", PASSWORD, "")
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let enrollment = json!({"code": invite, "password": PASSWORD});
        assert_eq!(
            account_request(
                &app,
                "/auth/invite",
                "https://example.invalid",
                "",
                "",
                enrollment.clone()
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            account_request(&app, "/auth/reset", ORIGIN, "", "", enrollment.clone()).await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            account_request(&app, "/auth/invite", ORIGIN, "", "", enrollment.clone()).await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            account_request(&app, "/auth/invite", ORIGIN, "", "", enrollment).await,
            StatusCode::BAD_REQUEST
        );
        let (member, session) = sign_in(&app, "member", "").await;
        let (other_member, _) = sign_in(&app, "member", "").await;
        let binding = session["binding"].as_str().unwrap();
        let replacement = "second fictional paper kite password";
        let change = json!({"current_password": PASSWORD, "new_password": replacement});
        assert_eq!(
            account_request(
                &app,
                "/auth/password",
                ORIGIN,
                &other_member,
                binding,
                change.clone()
            )
            .await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            account_request(&app, "/auth/password", ORIGIN, &member, binding, change).await,
            StatusCode::NO_CONTENT
        );
        for cookie in [&member, &other_member] {
            assert_eq!(
                session_request(&app, cookie).await.status(),
                StatusCode::UNAUTHORIZED
            );
        }

        let signed_in_again = login_request(&app, ORIGIN, "member", replacement, "").await;
        assert_eq!(signed_in_again.status(), StatusCode::OK);
        let cookie = signed_in_again.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split_once(';')
            .unwrap()
            .0;
        let reset = operate(&destination, &instance, "member", Operation::Reset)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            account_request(
                &app,
                "/auth/reset",
                ORIGIN,
                "",
                "",
                json!({"code": reset, "password": PASSWORD})
            )
            .await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            session_request(&app, cookie).await.status(),
            StatusCode::UNAUTHORIZED
        );
        let (member, _) = sign_in(&app, "member", "").await;
        assert!(
            operate(&destination, &instance, "member", Operation::Disable)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            session_request(&app, &member).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(session_request(&app, &owner).await.status(), StatusCode::OK);
    }
}
