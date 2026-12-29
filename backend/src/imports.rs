//! Isolated, write-only adapter. Never mount this router on the journal listener.
use crate::measurements::{ImportError, Sample, import};
use axum::{
    Router,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, StatusCode as Status, header},
    routing::post,
};
use chrono::DateTime;
use serde::Deserialize;
use sqlx::SqlitePool;
use std::{path::Path, sync::Arc};
use subtle::ConstantTimeEq;

const INVALID: Status = Status::UNPROCESSABLE_ENTITY;
const LIMIT: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    name: String,
    alias: String,
    #[serde(default)]
    allow_missing: bool,
    #[serde(default)]
    allow_any_source: bool,
}

impl Source {
    fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && !self.alias.is_empty()
            && self.alias.len() <= 64
            && self.alias != "manual"
            && self
                .alias
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    token: String,
    steps: Option<Source>,
    energy: Option<Source>,
    weight: Option<Source>,
}

impl Profile {
    fn valid(&self) -> bool {
        let daily = self.steps.is_some() || self.energy.is_some();
        self.token.len() == 64
            && self.token.bytes().all(|b| b.is_ascii_hexdigit())
            && daily != self.weight.is_some()
            && self.energy.as_ref().is_none_or(|s| !s.allow_any_source)
            && self
                .weight
                .as_ref()
                .is_none_or(|s| !s.allow_missing && !s.allow_any_source)
            && [&self.steps, &self.energy, &self.weight]
                .into_iter()
                .flatten()
                .all(Source::valid)
    }
}

/// Read the private configuration once at startup. Rotation requires restart.
/// A failed configuration never falls back to an unauthenticated route.
pub fn router(pool: SqlitePool, file: &Path) -> Option<Router> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?;
    if !file.is_absolute() || file.canonicalize().ok()?.starts_with(root) {
        return None;
    }
    let metadata = fs::symlink_metadata(file).ok()?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o077 != 0 || metadata.len() > 16384 {
        return None;
    }
    let profiles: Vec<Profile> = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    if !(1..=2).contains(&profiles.len()) || !profiles.iter().all(Profile::valid) {
        return None;
    }
    if let [a, b] = profiles.as_slice()
        && (a.token.eq_ignore_ascii_case(&b.token) || a.weight.is_some() == b.weight.is_some())
    {
        return None;
    }
    Some(
        Router::new()
            .route("/imports/v1/health", post(receive))
            .with_state((pool, Arc::new(profiles))),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    data: Data,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Data {
    metrics: Vec<Metric>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Metric {
    name: String,
    units: String,
    data: Vec<Point>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Point {
    qty: f64,
    date: String,
    source: Option<String>,
}

fn decode(bytes: &[u8]) -> Result<Export, Status> {
    // Serde also accepts positional arrays for structs. Require named objects
    // and deserialize the original bytes so duplicate fields fail validation.
    let json: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Status::BAD_REQUEST)?;
    for group in json["data"]["metrics"].as_array().ok_or(INVALID)? {
        let points = group["data"].as_array().ok_or(INVALID)?;
        if !points.iter().all(|p| p.is_object()) {
            return Err(INVALID);
        }
    }
    serde_json::from_slice(bytes).map_err(|_| INVALID)
}

fn timestamp(value: &str) -> Result<String, Status> {
    const FORMAT: &str = "%Y-%m-%d %H:%M:%S %z";
    let at = DateTime::parse_from_str(value, FORMAT).map_err(|_| INVALID)?;
    if at.format(FORMAT).to_string() != value {
        return Err(INVALID);
    }
    Ok(at.format("%Y-%m-%dT%H:%M:%S%:z").to_string())
}

async fn store(pool: &SqlitePool, profile: &Profile, export: Export) -> Result<Status, Status> {
    let mut times = Vec::new();
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for group in &export.data.metrics {
        let (metric, unit, source) = match (group.name.as_str(), group.units.as_str()) {
            ("step_count", "count") => ("steps", "steps", &profile.steps),
            ("dietary_energy", "kcal") => ("energy", "kcal", &profile.energy),
            ("weight", unit @ ("kg" | "lb")) => ("weight", unit, &profile.weight),
            _ => return Err(INVALID),
        };
        let source = source.as_ref().ok_or(INVALID)?;
        if !seen.insert(metric) {
            return Err(INVALID);
        }
        if rows.len() + group.data.len() > 512 {
            return Err(Status::PAYLOAD_TOO_LARGE);
        }
        for p in &group.data {
            match &p.source {
                Some(name) if source.allow_any_source => {
                    if name.trim().is_empty() || name.chars().any(char::is_control) {
                        return Err(INVALID);
                    }
                }
                Some(name) if name == &source.name => (),
                None if source.allow_missing => (),
                _ => return Err(INVALID),
            }
            times.push(timestamp(&p.date)?);
            rows.push((metric, unit, source.alias.as_str(), p.qty));
        }
    }
    let samples: Vec<_> = rows
        .into_iter()
        .zip(&times)
        .map(|((metric, unit, source, value), time)| Sample {
            metric,
            unit,
            source,
            value,
            observed_at: time,
        })
        .collect();
    import(pool, &samples).await.map_err(|err| match err {
        ImportError::Invalid => INVALID,
        ImportError::Storage => Status::SERVICE_UNAVAILABLE,
    })?;
    Ok(Status::NO_CONTENT)
}

fn authenticate<'a>(headers: &HeaderMap, profiles: &'a [Profile]) -> Result<&'a Profile, Status> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|_| values.next().is_none())
        .ok_or(Status::UNAUTHORIZED)?;
    profiles
        .iter()
        .find(|p| bool::from(p.token.as_bytes().ct_eq(value.as_bytes())))
        .ok_or(Status::UNAUTHORIZED)
}

async fn receive(
    State((pool, profiles)): State<(SqlitePool, Arc<Vec<Profile>>)>,
    req: Request,
) -> Result<Status, Status> {
    let headers = req.headers();
    let profile = authenticate(headers, &profiles)?;
    if req.uri().query().is_some() {
        return Err(Status::BAD_REQUEST);
    }
    let mut types = headers.get_all(header::CONTENT_TYPE).iter();
    let content_type = types
        .next()
        .and_then(|t| t.to_str().ok())
        .unwrap_or_default();
    if types.next().is_some()
        || headers.contains_key(header::CONTENT_ENCODING)
        || !content_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("application/json")
    {
        return Err(Status::UNSUPPORTED_MEDIA_TYPE);
    }
    let bytes = to_bytes(req.into_body(), LIMIT)
        .await
        .map_err(|_| Status::PAYLOAD_TOO_LARGE)?;
    store(&pool, profile, decode(&bytes)?).await
}
