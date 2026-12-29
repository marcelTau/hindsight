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
    protein: Option<Source>,
    caffeine: Option<Source>,
    daily_weight: Option<Source>,
    weight: Option<Source>,
}

impl Profile {
    fn valid(&self) -> bool {
        let daily = [
            &self.steps,
            &self.energy,
            &self.protein,
            &self.caffeine,
            &self.daily_weight,
        ];
        self.token.len() == 64
            && self.token.bytes().all(|b| b.is_ascii_hexdigit())
            && daily.iter().any(|s| s.is_some()) != self.weight.is_some()
            && self
                .weight
                .as_ref()
                .is_none_or(|s| !s.allow_missing && !s.allow_any_source)
            && daily
                .into_iter()
                .chain([&self.weight])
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
    metrics: Vec<Group>,
}

// Unknown metrics may have a different point schema. The fallback identifies
// the group but is never accepted as a reading for an enabled metric.
#[derive(Deserialize)]
#[serde(untagged)]
enum Group {
    Standard(Metric),
    Other { name: String },
}

impl Group {
    fn name(&self) -> &str {
        match self {
            Self::Standard(group) => &group.name,
            Self::Other { name } => name,
        }
    }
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

fn decode(bytes: &[u8], profile: &Profile) -> Result<Export, Status> {
    // Serde also accepts positional arrays for structs. Require named objects
    // and deserialize the original bytes so duplicate fields fail validation.
    let json: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Status::BAD_REQUEST)?;
    let mut count = 0;
    for group in json["data"]["metrics"].as_array().ok_or(INVALID)? {
        let points = group["data"].as_array().ok_or(INVALID)?;
        count += points.len();
        if count > 512 {
            return Err(Status::PAYLOAD_TOO_LARGE);
        }
        let name = group["name"].as_str().ok_or(INVALID)?;
        if name.trim().is_empty()
            || (profile
                .source(canonical_name(name))
                .is_some_and(Option::is_some)
                && !points.iter().all(|p| p.is_object()))
        {
            return Err(INVALID);
        }
    }
    serde_json::from_slice(bytes).map_err(|_| INVALID)
}

fn canonical_name(name: &str) -> &str {
    match name {
        "weight_body_mass" => "weight",
        "dietary_protein" => "protein",
        "dietary_caffeine" => "caffeine",
        other => other,
    }
}

impl Profile {
    // Distinguish unknown names from recognized metrics disabled for this token.
    fn source(&self, name: &str) -> Option<&Option<Source>> {
        match name {
            "step_count" => Some(&self.steps),
            "dietary_energy" => Some(&self.energy),
            "protein" => Some(&self.protein),
            "caffeine" => Some(&self.caffeine),
            "weight" if self.daily_weight.is_some() => Some(&self.daily_weight),
            "weight" => Some(&self.weight),
            _ => None,
        }
    }
}

fn timestamp(value: &str) -> Result<String, Status> {
    const FORMAT: &str = "%Y-%m-%d %H:%M:%S %z";
    let at = DateTime::parse_from_str(value, FORMAT).map_err(|_| INVALID)?;
    if at.format(FORMAT).to_string() != value {
        return Err(INVALID);
    }
    Ok(at.format("%Y-%m-%dT%H:%M:%S%:z").to_string())
}

fn log_label(name: &str) -> &str {
    if name.len() <= 48
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    {
        name
    } else {
        "[redacted]"
    }
}

async fn store(pool: &SqlitePool, profile: &Profile, export: Export) -> Result<Status, Status> {
    let mut times = Vec::new();
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut disabled = false;
    for incoming in &export.data.metrics {
        let name = canonical_name(incoming.name());
        let Some(source) = profile.source(name) else {
            eprintln!(
                "Health import skipped unsupported metric: {}",
                log_label(name)
            );
            continue;
        };
        let Some(source) = source else {
            eprintln!(
                "Health import skipped metric disabled for profile: {}",
                incoming.name()
            );
            disabled = true;
            continue;
        };
        let Group::Standard(group) = incoming else {
            return Err(INVALID);
        };
        let (metric, unit) = match (name, group.units.as_str()) {
            ("step_count", "count") => ("steps", "steps"),
            ("dietary_energy", "kcal") => ("energy", "kcal"),
            ("protein", "g" | "mg") => ("protein", "g"),
            ("caffeine", "mg" | "g" | "µg" | "mcg") => ("caffeine", "mg"),
            ("weight", unit @ ("kg" | "lb")) if profile.daily_weight.is_some() => {
                ("daily_weight", unit)
            }
            ("weight", unit @ ("kg" | "lb")) => ("weight", unit),
            _ => return Err(INVALID),
        };
        if !seen.insert(metric) {
            return Err(INVALID);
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
            let value = match (metric, group.units.as_str()) {
                ("caffeine", "g") => p.qty * 1000.0,
                ("caffeine", "µg" | "mcg") | ("protein", "mg") => p.qty / 1000.0,
                _ => p.qty,
            };
            rows.push((metric, unit, source.alias.as_str(), value));
        }
    }
    // Keep a wrong-profile upload visible to the sender.
    if disabled && seen.is_empty() {
        return Err(INVALID);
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
    store(&pool, profile, decode(&bytes, profile)?).await
}

#[cfg(test)]
mod tests {
    use super::log_label;

    #[test]
    fn skipped_metric_labels_are_bounded_and_single_line() {
        assert_eq!(log_label("active_energy"), "active_energy");
        assert_eq!(log_label("vitamin_b12"), "vitamin_b12");
        for invalid in ["bad\nlabel", "private value", &"a".repeat(64)] {
            assert_eq!(log_label(invalid), "[redacted]");
        }
    }
}
