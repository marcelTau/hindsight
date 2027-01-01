//! Resolve journal ownership from a bound browser session inside the data transaction.
use crate::Error;
use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
};
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::sync::Arc;

pub const COOKIE: &str = "__Host-hindsight";
pub const BINDING: &str = "x-hindsight-session";
pub const IDLE_SECONDS: i64 = 30 * 60;
const RENEW_AFTER_SECONDS: i64 = 60;

#[derive(Clone, Copy)]
pub(crate) enum Scope {
    Legacy,
    Household(i64),
}

#[derive(Clone)]
pub(crate) struct Journal {
    pool: SqlitePool,
    household: Option<Arc<Household>>,
}

struct Household {
    origin: HeaderValue,
    clock: Box<dyn Fn() -> i64 + Send + Sync>,
}

impl Journal {
    pub(crate) fn legacy(pool: SqlitePool) -> Self {
        Self {
            pool,
            household: None,
        }
    }

    pub(crate) fn household(
        pool: SqlitePool,
        origin: HeaderValue,
        clock: impl Fn() -> i64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            pool,
            household: Some(Arc::new(Household {
                origin,
                clock: Box::new(clock),
            })),
        }
    }
}

pub(crate) struct JournalContext {
    pool: SqlitePool,
    bound: Option<BoundSession>,
}

struct BoundSession {
    household: Arc<Household>,
    digest: Vec<u8>,
    binding: String,
}

fn session_required() -> Error {
    Error(
        StatusCode::UNAUTHORIZED,
        "session".into(),
        "session_required",
    )
}

impl FromRequestParts<Journal> for JournalContext {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &Journal) -> Result<Self, Error> {
        let bound = if let Some(household) = &state.household {
            if !parts.method.is_safe() && !matches_origin(&parts.headers, &household.origin) {
                return Err(Error(
                    StatusCode::FORBIDDEN,
                    "origin".into(),
                    "origin_required",
                ));
            }
            let token = cookie(&parts.headers).ok_or_else(session_required)?;
            let binding = session_binding(&parts.headers).ok_or_else(session_required)?;
            Some(BoundSession {
                household: household.clone(),
                digest: digest(token),
                binding: binding.to_owned(),
            })
        } else {
            None
        };
        Ok(Self {
            pool: state.pool.clone(),
            bound,
        })
    }
}

impl JournalContext {
    pub(crate) async fn read(self) -> Result<(Transaction<'static, Sqlite>, Scope), Error> {
        self.begin(false).await
    }

    pub(crate) async fn write(self) -> Result<(Transaction<'static, Sqlite>, Scope), Error> {
        self.begin(true).await
    }

    async fn begin(self, write: bool) -> Result<(Transaction<'static, Sqlite>, Scope), Error> {
        let mut tx = if write && self.bound.is_some() {
            self.pool.begin_with("BEGIN IMMEDIATE").await?
        } else {
            self.pool.begin().await?
        };
        let Some(session) = self.bound else {
            return Ok((tx, Scope::Legacy));
        };
        let now = (session.household.clock)();
        let (account_id, idle_until): (i64, i64) = sqlx::query_as(
            "SELECT a.id, s.idle_until FROM temp.preview_sessions AS s JOIN accounts AS a
               ON a.id = s.account_id AND a.credential_revision = s.revision
             WHERE s.token_digest = ? AND s.binding = ? AND a.state = 'active'
               AND s.idle_until > ? AND s.expires_at > ?",
        )
        .bind(&session.digest)
        .bind(&session.binding)
        .bind(now)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(session_required)?;
        if idle_until <= now + IDLE_SECONDS - RENEW_AFTER_SECONDS {
            sqlx::query("UPDATE temp.preview_sessions SET idle_until = ? WHERE token_digest = ?")
                .bind(now + IDLE_SECONDS)
                .bind(session.digest)
                .execute(&mut *tx)
                .await?;
        }
        Ok((tx, Scope::Household(account_id)))
    }
}

pub fn matches_origin(headers: &HeaderMap, origin: &HeaderValue) -> bool {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    origins.next() == Some(origin) && origins.next().is_none()
}

pub fn cookie(headers: &HeaderMap) -> Option<&str> {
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

pub fn session_binding(headers: &HeaderMap) -> Option<&str> {
    let mut bindings = headers.get_all(BINDING).iter();
    bindings
        .next()
        .and_then(|value| value.to_str().ok())
        .filter(|binding| valid_token(binding) && bindings.next().is_none())
}

pub fn valid_token(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub fn random_token() -> Result<String, StatusCode> {
    use std::fmt::Write;
    use tokio_rustls::rustls::crypto::ring;

    let mut bytes = [0; 32];
    ring::default_provider()
        .secure_random
        .fill(&mut bytes)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut token = String::with_capacity(64);
    for byte in bytes {
        write!(token, "{byte:02x}").unwrap();
    }
    Ok(token)
}
