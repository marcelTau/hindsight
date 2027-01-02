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
#[cfg(test)]
use hindsight::journal_access::BINDING;
use hindsight::journal_access::{COOKIE, IDLE_SECONDS, cookie, matches_origin, session_binding};
pub(crate) use hindsight::journal_access::{digest, random_token, valid_token};
use serde::{Deserialize, Serialize};
use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};
use std::{
    collections::HashMap,
    path::Path,
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex, Semaphore};
use zeroize::Zeroizing;

const MAX_SESSION_SECONDS: i64 = 12 * 60 * 60;
const RATE_WINDOW_SECONDS: i64 = 60;
const MAX_ATTEMPTS_PER_LOGIN: u8 = 6;
const MAX_ATTEMPTS_TOTAL: u8 = 24;
const VERIFIER_PREFIX: &str = "$argon2id$v=19$m=19456,t=2,p=1$";

#[derive(Clone, Copy)]
pub(crate) enum Preview {
    SignIn,
    Accounts,
    Journal,
    Pilot,
}

impl Preview {
    fn manages_accounts(self) -> bool {
        !matches!(self, Self::SignIn)
    }

    pub(crate) fn shows_journal(self) -> bool {
        matches!(self, Self::Journal | Self::Pilot)
    }
}

struct AuthState {
    pool: SqlitePool,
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
        if matches_origin(headers, &self.origin) {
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
    account_key: String,
    binding: String,
    health_setup: bool,
}

pub(crate) async fn router(
    directory: &Path,
    expected_instance: &str,
    origin: String,
    preview: Preview,
) -> Result<Router, &'static str> {
    let state = open(directory, expected_instance, origin, preview).await?;
    let auth = routes(state.clone());
    if preview.shows_journal() {
        let pool = state.pool.clone();
        let origin = state.origin.clone();
        Ok(
            auth.merge(hindsight::household_router(pool, origin, move || {
                state.now()
            })),
        )
    } else {
        Ok(auth)
    }
}

pub(crate) async fn pilot_routers(
    directory: &Path,
    expected_instance: &str,
    origin: String,
    upload_endpoint: String,
) -> Result<(Router, Router), &'static str> {
    let state = open(directory, expected_instance, origin, Preview::Pilot).await?;
    hindsight::imports::initialize_devices(&state.pool)
        .await
        .map_err(|_| "Cannot initialize household upload storage")?;
    let auth = routes(state.clone());
    let pool = state.pool.clone();
    let upload = hindsight::imports::household_router(pool.clone());
    let browser = hindsight::household_pilot_router(
        pool,
        state.origin.clone(),
        upload_endpoint,
        move || state.now(),
    )?;
    Ok((auth.merge(browser), upload))
}

pub(crate) async fn operator_pool(
    directory: &Path,
    expected_instance: &str,
) -> Result<SqlitePool, &'static str> {
    let state = open(
        directory,
        expected_instance,
        "https://127.0.0.1".to_owned(),
        Preview::Accounts,
    )
    .await?;
    Ok(state.pool.clone())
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
    let options = prepared_options(directory, expected)?
        .read_only(!preview.manages_accounts())
        .pragma("temp_store", "MEMORY");
    // Use one connection so the authorization check and each journal operation
    // see the same ephemeral sessions. A lost connection requires new sign-ins.
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .after_connect(|connection, _| {
            Box::pin(async move {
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
                .execute(connection)
                .await?;
                Ok(())
            })
        })
        .connect_with(options)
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
    .fetch_one(&pool)
    .await
    .map_err(|_| "Cannot verify prepared journal")?;
    if !matched {
        return Err("Prepared journal does not match the expected instance");
    }
    let dummy_verifier = tokio::task::spawn_blocking(|| make_verifier(b"preview timing fixture"))
        .await
        .map_err(|_| "Cannot initialize password verification")??;
    Ok(Arc::new(AuthState {
        pool,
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
    let account: Option<(i64, i64, String, String)> = sqlx::query_as(
        "SELECT id, credential_revision, account_key, password_verifier
         FROM accounts WHERE login = ? AND state = 'active' AND password_verifier IS NOT NULL",
    )
    .bind(key)
    .fetch_optional(&state.pool)
    .await
    .map_err(db_error)?;
    let (account, candidate) = match account {
        Some((id, revision, account_key, verifier)) if verifier.starts_with(VERIFIER_PREFIX) => {
            (Some((id, revision, account_key)), verifier)
        }
        _ => (None, state.dummy_verifier.clone()),
    };
    let valid = tokio::task::spawn_blocking(move || {
        let _worker = worker;
        password_matches(&candidate, password.as_bytes())
    })
    .await
    .map_err(db_error)?;
    let (id, revision, account_key) = account.filter(|_| valid).ok_or(StatusCode::UNAUTHORIZED)?;
    let token = random_token()?;
    let binding = random_token()?;
    let now = state.now();
    let mut tx = state.pool.begin().await.map_err(db_error)?;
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
        account_key,
        binding,
        health_setup: matches!(state.preview, Preview::Pilot),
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
    let session: Option<(String, String, String)> = sqlx::query_as(
        "SELECT accounts.login, accounts.account_key, sessions.binding FROM temp.preview_sessions AS sessions
         JOIN accounts ON accounts.id = sessions.account_id AND accounts.credential_revision = sessions.revision
         WHERE token_digest = ? AND idle_until > ? AND expires_at > ? AND accounts.state = 'active'",
    )
    .bind(digest(token)).bind(now).bind(now)
    .fetch_optional(&state.pool).await.map_err(db_error)?;
    session
        .map(|(login, account_key, binding)| {
            Json(Session {
                login,
                account_key,
                binding,
                health_setup: matches!(state.preview, Preview::Pilot),
            })
        })
        .ok_or(StatusCode::UNAUTHORIZED)
}

async fn logout(
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    state.check_origin(&headers)?;
    let token = cookie(&headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let binding = session_binding(&headers).ok_or(StatusCode::FORBIDDEN)?;
    let removed =
        sqlx::query("DELETE FROM temp.preview_sessions WHERE token_digest = ? AND binding = ?")
            .bind(digest(token))
            .bind(binding)
            .execute(&state.pool)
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
    let mut connection = state.pool.acquire().await.map_err(db_error)?;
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
    let binding = session_binding(&headers).ok_or(StatusCode::FORBIDDEN)?;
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
    .fetch_optional(&state.pool)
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
    let mut tx = state
        .pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(db_error)?;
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
    use sqlx::{ConnectOptions, Connection};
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

    async fn journal_request(
        app: &Router,
        method: &str,
        path: &str,
        browser: (&str, &str),
        body: Value,
        expected: StatusCode,
    ) -> Value {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header(header::ORIGIN, ORIGIN)
                    .header(header::COOKIE, browser.0)
                    .header(BINDING, browser.1)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(
            status,
            expected,
            "{method} {path} {}",
            String::from_utf8_lossy(&bytes)
        );
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        }
    }

    async fn sample_upload(router: &Router, token: &str, steps: i32) -> StatusCode {
        router
            .clone()
            .oneshot(
                Request::post("/imports/v1/health")
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "data":{"metrics":[{"name":"step_count","units":"count",
                                "data":[{"qty":steps,"date":"2030-01-02 00:00:00 +0000"}]}]}
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn journals_scope_every_route_to_the_bound_account() {
        use crate::account_lifecycle::{Operation, operate};
        use StatusCode as S;

        let tmp = tempfile::tempdir().unwrap();
        let backup = tmp.path().join("backup.sqlite");
        let legacy = hindsight::open(&backup).await.unwrap();
        sqlx::query("INSERT INTO days(day, note) VALUES ('2030-01-02', 'Paper kite')")
            .execute(&legacy)
            .await
            .unwrap();
        legacy.close().await;
        let directory = tmp.path().join("prepared");
        let instance = crate::owner_adoption::prepare(&backup, &directory, "owner")
            .await
            .unwrap();
        let mut db = prepared_options(&directory, &instance)
            .unwrap()
            .connect()
            .await
            .unwrap();
        sqlx::query("UPDATE accounts SET state='active', password_verifier=?, credential_revision=1 WHERE login='owner'")
            .bind(make_verifier(PASSWORD.as_bytes()).unwrap()).execute(&mut db).await.unwrap();
        db.close().await.unwrap();
        let invitation = operate(&directory, &instance, "member", Operation::Invite)
            .await
            .unwrap()
            .unwrap();
        let (app, uploader) = pilot_routers(
            &directory,
            &instance,
            ORIGIN.to_owned(),
            "https://127.0.0.1:12346/imports/v1/health".to_owned(),
        )
        .await
        .unwrap();
        assert_eq!(
            account_request(
                &app,
                "/auth/invite",
                ORIGIN,
                "",
                "",
                json!({
                    "code":invitation,"password":PASSWORD,
                })
            )
            .await,
            S::NO_CONTENT
        );
        let (owner_cookie, owner_session) = sign_in(&app, "owner", "").await;
        let (member_cookie, member_session) = sign_in(&app, "member", "").await;
        let owner = (
            owner_cookie.as_str(),
            owner_session["binding"].as_str().unwrap(),
        );
        let member = (
            member_cookie.as_str(),
            member_session["binding"].as_str().unwrap(),
        );
        assert_ne!(owner_session["account_key"], member_session["account_key"]);

        let day = "2030-01-02";
        let day_api = "/api/v1/days/2030-01-02";
        let measures = "/api/v1/days/2030-01-02/measurements";
        let trends = "/api/v1/analytics?start=2030-01-02&end=2030-01-02";
        let events = "/api/v1/events?start=2030-01-02&end=2030-01-02";
        let habits = "/api/v1/habits?start=2030-01-02";
        let writing = "/api/v1/writing";
        let steps = "/api/v1/comparisons/steps?start=2030-01-02&threshold=100";
        let habit_options = format!("{day_api}/habits");
        for path in [
            day_api,
            measures,
            trends,
            events,
            habits,
            writing,
            steps,
            &habit_options,
            "/api/v1/questions/1",
        ] {
            journal_request(&app, "GET", path, ("", ""), Value::Null, S::UNAUTHORIZED).await;
            journal_request(
                &app,
                "GET",
                path,
                (member.0, owner.1),
                Value::Null,
                S::UNAUTHORIZED,
            )
            .await;
        }
        let rejected = app
            .clone()
            .oneshot(
                Request::patch(day_api)
                    .header(header::ORIGIN, "https://wrong.invalid")
                    .header(header::COOKIE, owner.0)
                    .header(BINDING, owner.1)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"note":"wrong origin"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rejected.status(), S::FORBIDDEN);
        assert_eq!(
            journal_request(&app, "GET", day_api, owner, Value::Null, S::OK).await["note"],
            "Paper kite"
        );
        assert!(
            journal_request(&app, "GET", day_api, member, Value::Null, S::OK).await["note"]
                .is_null()
        );
        let mut examples = Vec::new();
        for (browser, note, score, total, weight, tag) in [
            (owner, "Paper kite", 8, 120, 60, "Sketch"),
            (member, "Paper boat", 3, 20, 70, "sketch"),
        ] {
            let question = journal_request(
                &app,
                "POST",
                "/api/v1/questions",
                browser,
                json!({"wording":"What did you make?"}),
                S::OK,
            )
            .await["id"]
                .as_i64()
                .unwrap();
            let habit = journal_request(
                &app,
                "POST",
                "/api/v1/habits",
                browser,
                json!({"name":"Fold paper","start_day":day}),
                S::OK,
            )
            .await["id"]
                .as_i64()
                .unwrap();
            let event = journal_request(
                &app,
                "POST",
                "/api/v1/events",
                browser,
                json!({"kind":"event","label":"Paper workshop","start_day":day}),
                S::CREATED,
            )
            .await["id"]
                .as_i64()
                .unwrap();
            let day_view = journal_request(
                &app,
                "PATCH",
                day_api,
                browser,
                json!({
                    "note":note,"happiness":score,"steps":total,"tags":[tag],
                    "reflections":[{"id":question,"wording":"What did you make?","answer":note}],
                }),
                S::OK,
            )
            .await;
            assert_eq!(day_view["tags"], json!([tag]));
            assert_eq!(day_view["reflections"][0]["answer"], note);
            journal_request(
                &app,
                "PUT",
                &format!("{habit_options}/{habit}"),
                browser,
                json!({"outcome":"completed"}),
                S::OK,
            )
            .await;
            let weight_id = journal_request(&app, "PATCH", measures, browser,
                json!({"action":"set","metric":"weight","value":weight,"unit":"kg","observed_at":"2030-01-02T10:00:00+00:00"}),
                S::OK).await["weights"][0]["id"].as_i64().unwrap();
            examples.push((
                browser, note, score, total, weight, tag, question, habit, event, weight_id,
            ));
        }
        for (index, &(browser, note, score, total, weight, tag, question, habit, event, _)) in
            examples.iter().enumerate()
        {
            let (_, _, _, _, _, _, foreign_question, foreign_habit, foreign_event, foreign_weight) =
                examples[1 - index];
            let choices = journal_request(&app, "GET", writing, browser, Value::Null, S::OK).await;
            assert_eq!(choices["tags"], json!([tag]));
            assert!(
                choices["questions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|q| q["id"] != foreign_question)
            );
            let answer = journal_request(
                &app,
                "GET",
                &format!("/api/v1/questions/{question}"),
                browser,
                Value::Null,
                S::OK,
            )
            .await;
            assert_eq!(answer[0]["answer"], note);
            assert_eq!(
                journal_request(
                    &app,
                    "GET",
                    &format!("/api/v1/questions/{foreign_question}"),
                    browser,
                    Value::Null,
                    S::OK
                )
                .await,
                json!([]),
            );
            for (method, path, body, status) in [
                (
                    "PATCH",
                    format!("/api/v1/questions/{foreign_question}"),
                    json!({"archived":true}),
                    S::UNPROCESSABLE_ENTITY,
                ),
                (
                    "PATCH",
                    day_api.to_owned(),
                    json!({"note":"rolled back","reflections":[{"id":foreign_question,"wording":"What did you make?","answer":"wrong account"}]}),
                    S::UNPROCESSABLE_ENTITY,
                ),
                (
                    "PATCH",
                    format!("/api/v1/habits/{foreign_habit}"),
                    json!({"name":"Other account"}),
                    S::NOT_FOUND,
                ),
                (
                    "PUT",
                    format!("{habit_options}/{foreign_habit}"),
                    json!({"outcome":"completed"}),
                    S::NOT_FOUND,
                ),
                (
                    "GET",
                    format!("/api/v1/comparisons/habits/{foreign_habit}?start={day}"),
                    Value::Null,
                    S::NOT_FOUND,
                ),
                (
                    "PATCH",
                    format!("/api/v1/events/{foreign_event}"),
                    json!({"label":"Other account"}),
                    S::NOT_FOUND,
                ),
                (
                    "DELETE",
                    format!("/api/v1/events/{foreign_event}"),
                    Value::Null,
                    S::NOT_FOUND,
                ),
                (
                    "PATCH",
                    measures.to_owned(),
                    json!({"action":"clear","id":foreign_weight}),
                    S::CONFLICT,
                ),
            ] {
                journal_request(&app, method, &path, browser, body, status).await;
            }
            let comparison = journal_request(
                &app,
                "GET",
                &format!("/api/v1/comparisons/habits/{habit}?start={day}"),
                browser,
                Value::Null,
                S::OK,
            )
            .await;
            assert_eq!(comparison["completed"]["mean"], f64::from(score));
            for path in [habits, &habit_options, trends] {
                let body = journal_request(&app, "GET", path, browser, Value::Null, S::OK).await;
                assert_eq!(body["habits"].as_array().unwrap().len(), 1);
                assert_eq!(body["habits"][0]["id"], habit);
            }
            let trend = journal_request(&app, "GET", trends, browser, Value::Null, S::OK).await;
            assert_eq!(trend["days"][0]["steps"]["value"], total);
            assert_eq!(trend["days"][0]["checked"], json!([habit]));
            assert_eq!(trend["days"][0]["weights"][0]["value"], f64::from(weight));
            let comparison = journal_request(&app, "GET", steps, browser, Value::Null, S::OK).await;
            assert_eq!(comparison["days"][0]["steps"], total);
            assert_eq!(comparison["days"][0]["happiness"], score);
            let events = journal_request(&app, "GET", events, browser, Value::Null, S::OK).await;
            assert_eq!(events["events"].as_array().unwrap().len(), 1);
            assert_eq!(events["events"][0]["id"], event);
            let again = journal_request(&app, "GET", day_api, browser, Value::Null, S::OK).await;
            assert_eq!(again["note"], note);
            let endpoint = "/api/v1/habits/order";
            for payload in [
                json!({"id":foreign_habit,"after":null}),
                json!({"id":habit,"after":foreign_habit}),
            ] {
                journal_request(
                    &app,
                    "PUT",
                    endpoint,
                    browser,
                    payload,
                    S::UNPROCESSABLE_ENTITY,
                )
                .await;
            }
            let extra = journal_request(
                &app,
                "POST",
                "/api/v1/habits",
                browser,
                json!({"name":"Cut paper","start_day":day}),
                S::OK,
            )
            .await;
            let result = journal_request(
                &app,
                "PUT",
                endpoint,
                browser,
                json!({"id":extra["id"],"after":null}),
                S::OK,
            )
            .await;
            assert_eq!(result["ids"], json!([extra["id"], habit]));
            for path in [habits, &habit_options, trends] {
                let view = journal_request(&app, "GET", path, browser, Value::Null, S::OK).await;
                assert_eq!(view["habits"][0]["id"], extra["id"]);
            }
        }
        let setup = "/api/v1/health-setup";
        journal_request(&app, "GET", setup, ("", ""), Value::Null, S::UNAUTHORIZED).await;
        let owner_token = journal_request(&app, "POST", setup, owner, Value::Null, S::OK).await;
        let member_token = journal_request(&app, "POST", setup, member, Value::Null, S::OK).await;
        let owner_token = owner_token["token"].as_str().unwrap();
        let member_token = member_token["token"].as_str().unwrap();
        assert_ne!(owner_token, member_token);
        assert_eq!(sample_upload(&app, owner_token, 5).await, S::NOT_FOUND);
        assert_eq!(sample_upload(&uploader, "", 5).await, S::UNAUTHORIZED);
        assert_eq!(
            sample_upload(&uploader, owner_token, 150).await,
            S::NO_CONTENT
        );
        for _ in 0..2 {
            assert_eq!(
                sample_upload(&uploader, member_token, 25).await,
                S::NO_CONTENT
            );
        }
        assert_eq!(
            journal_request(&app, "GET", measures, owner, Value::Null, S::OK).await["steps"]["value"],
            150
        );
        assert_eq!(
            journal_request(&app, "GET", measures, member, Value::Null, S::OK).await["steps"]["value"],
            25
        );
        for browser in [owner, member] {
            let result = journal_request(&app, "GET", setup, browser, Value::Null, S::OK).await;
            assert!(result["connected"].as_bool().unwrap());
            assert!(result["last_received_at"].is_i64());
            assert!(result["qr"].is_array());
            assert!(result.get("token").is_none());
        }
        journal_request(&uploader, "GET", day_api, owner, Value::Null, S::NOT_FOUND).await;
        let next_token = journal_request(&app, "POST", setup, member, Value::Null, S::OK).await;
        let next_token = next_token["token"].as_str().unwrap();
        assert_eq!(
            sample_upload(&uploader, member_token, 90).await,
            S::UNAUTHORIZED
        );
        assert_eq!(
            sample_upload(&uploader, next_token, 29).await,
            S::NO_CONTENT
        );
        journal_request(&app, "DELETE", setup, owner, Value::Null, S::NO_CONTENT).await;
        assert_eq!(
            sample_upload(&uploader, owner_token, 90).await,
            S::UNAUTHORIZED
        );
        operate(&directory, &instance, "member", Operation::Disable)
            .await
            .unwrap();
        journal_request(
            &app,
            "PATCH",
            day_api,
            member,
            json!({"note":"disabled"}),
            S::UNAUTHORIZED,
        )
        .await;
        assert_eq!(
            sample_upload(&uploader, next_token, 30).await,
            S::UNAUTHORIZED
        );
        journal_request(&app, "GET", day_api, owner, Value::Null, S::OK).await;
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
            .fetch_one(&state.pool)
            .await
            .unwrap();
        let owner_view = session_request(&app, &owner).await;
        let owner_view = to_bytes(owner_view.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&owner_view).unwrap(),
            owner_session
        );
        let idle_after: i64 = sqlx::query_scalar("SELECT idle_until FROM temp.preview_sessions")
            .fetch_one(&state.pool)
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
                .execute(&state.pool)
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
