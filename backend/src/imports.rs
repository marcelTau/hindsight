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
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::{path::Path, sync::Arc};
use subtle::ConstantTimeEq;

const INVALID: Status = Status::UNPROCESSABLE_ENTITY;
const LIMIT: usize = 256 * 1024;
const PROFILE_LIMIT: usize = 16 * 1024;

#[path = "import_devices.rs"]
mod devices;
pub use devices::{
    adopt_device, household_router, initialize_devices, provision_device, revoke_device,
};
pub(crate) use devices::{disconnect_phone, phone_status, provision_phone};

#[derive(Deserialize, Serialize)]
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

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    #[serde(default, deserialize_with = "profile_token", skip_serializing)]
    token: Option<String>,
    steps: Option<Source>,
    energy: Option<Source>,
    protein: Option<Source>,
    caffeine: Option<Source>,
    daily_weight: Option<Source>,
    weight: Option<Source>,
}

fn profile_token<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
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
        daily.iter().any(|s| s.is_some()) != self.weight.is_some()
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
    if !metadata.is_file()
        || metadata.permissions().mode() & 0o077 != 0
        || metadata.len() > PROFILE_LIMIT as u64
    {
        return None;
    }
    let profiles: Vec<Profile> = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    if !(1..=2).contains(&profiles.len())
        || !profiles
            .iter()
            .all(|profile| profile.valid() && profile.token.as_deref().is_some_and(valid_token))
    {
        return None;
    }
    if let [a, b] = profiles.as_slice()
        && (matches!((&a.token, &b.token), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
            || a.weight.is_some() == b.weight.is_some())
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
            eprintln!("Health import rejected: over 512 points. Check daily grouping.");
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

// Compare against the midpoint in the input unit. Dividing by 4.184 first
// can move exact decimal ties below the rounding boundary. Each thousandth
// of a kcal is 4184 microkilojoules, so each half-step is 2092.
fn kcal_from_kj(kj: f64) -> Result<f64, Status> {
    if !(0.0..=418_400.0).contains(&kj) {
        return Err(INVALID);
    }
    let lower = (kj * 1_000_000.0 / 4184.0).floor();
    let midpoint = (2.0 * lower + 1.0) * 2092.0 / 1_000_000.0;
    let rounded = if kj >= midpoint { lower + 1.0 } else { lower };
    if kj > 0.0 && rounded == 0.0 {
        return Err(INVALID);
    }
    Ok(rounded / 1000.0)
}

struct Reading<'a> {
    metric: &'a str,
    unit: &'a str,
    source: &'a str,
    value: f64,
    time: String,
}

impl Reading<'_> {
    fn sample(&self) -> Sample<'_> {
        Sample {
            metric: self.metric,
            unit: self.unit,
            source: self.source,
            value: self.value,
            observed_at: &self.time,
        }
    }
}

fn readings<'a>(
    profile: &'a Profile,
    export: &'a Export,
    log_skipped: bool,
) -> Result<Vec<Reading<'a>>, Status> {
    let mut readings = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut disabled = false;
    for incoming in &export.data.metrics {
        let name = canonical_name(incoming.name());
        let Some(source) = profile.source(name) else {
            if log_skipped {
                eprintln!(
                    "Health import skipped unsupported metric: {}",
                    log_label(name)
                );
            }
            continue;
        };
        let Some(source) = source else {
            if log_skipped {
                eprintln!(
                    "Health import skipped metric disabled for profile: {}",
                    incoming.name()
                );
            }
            disabled = true;
            continue;
        };
        let Group::Standard(group) = incoming else {
            return Err(INVALID);
        };
        let (metric, unit) = match (name, group.units.as_str()) {
            ("step_count", "count") => ("steps", "steps"),
            ("dietary_energy", "kcal" | "kJ") => ("energy", "kcal"),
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
            let time = timestamp(&p.date)?;
            let value = match (metric, group.units.as_str()) {
                ("energy", "kJ") => kcal_from_kj(p.qty)?,
                ("caffeine", "g") => p.qty * 1000.0,
                ("caffeine", "µg" | "mcg") | ("protein", "mg") => p.qty / 1000.0,
                _ => p.qty,
            };
            readings.push(Reading {
                metric,
                unit,
                source: &source.alias,
                value,
                time,
            });
        }
    }
    // Keep a wrong-profile upload visible to the sender.
    if disabled && seen.is_empty() {
        return Err(INVALID);
    }
    Ok(readings)
}

fn storage_status(err: ImportError) -> Status {
    match err {
        ImportError::Invalid => INVALID,
        ImportError::Storage => Status::SERVICE_UNAVAILABLE,
    }
}

async fn store(pool: &SqlitePool, profile: &Profile, export: Export) -> Result<Status, Status> {
    let readings = readings(profile, &export, true)?;
    let samples: Vec<_> = readings.iter().map(Reading::sample).collect();
    import(pool, &samples).await.map_err(storage_status)?;
    Ok(Status::NO_CONTENT)
}

fn bearer(headers: &HeaderMap) -> Result<&str, Status> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    values
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|_| values.next().is_none())
        .ok_or(Status::UNAUTHORIZED)
}

fn authenticate<'a>(headers: &HeaderMap, profiles: &'a [Profile]) -> Result<&'a Profile, Status> {
    let token = bearer(headers)?;
    profiles
        .iter()
        .find(|p| {
            p.token
                .as_ref()
                .is_some_and(|configured| bool::from(configured.as_bytes().ct_eq(token.as_bytes())))
        })
        .ok_or(Status::UNAUTHORIZED)
}

async fn receive(
    State((pool, profiles)): State<(SqlitePool, Arc<Vec<Profile>>)>,
    req: Request,
) -> Result<Status, Status> {
    let diagnostics = (std::env::var("HINDSIGHT_DEBUG_UPLOAD").as_deref() == Ok("1"))
        .then_some(Path::new("/diagnostics"));
    receive_upload(&pool, &profiles, req, diagnostics).await
}

async fn receive_upload(
    pool: &SqlitePool,
    profiles: &[Profile],
    req: Request,
    diagnostics: Option<&Path>,
) -> Result<Status, Status> {
    let profile = authenticate(req.headers(), profiles)?;
    let bytes = body(req).await?;
    let result = match decode(&bytes, profile) {
        Ok(export) => store(pool, profile, export).await,
        Err(status) => Err(status),
    };
    if let Some(dir) = diagnostics {
        let status = result.unwrap_or_else(|s| s);
        if snapshot(dir, &bytes, status).is_err() {
            eprintln!("Could not save private upload diagnostic");
        }
    }
    result
}

async fn body(req: Request) -> Result<axum::body::Bytes, Status> {
    let headers = req.headers();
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
    to_bytes(req.into_body(), LIMIT).await.map_err(|_| {
        eprintln!(
            "Health import rejected while reading body (256 KiB limit). Check daily grouping."
        );
        Status::PAYLOAD_TOO_LARGE
    })
}

// Only the latest completed request. Use a private tmpfs separate from journal
// backups and publish atomically so a local reader never sees half a request.
fn snapshot(dir: &Path, bytes: &[u8], status: Status) -> std::io::Result<()> {
    use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, sync::Mutex};
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = dir.join(".pending");
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let record = serde_json::json!({
        "completed_utc": DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339(),
        "http_status": status.as_u16(),
        "payload": serde_json::from_slice::<serde_json::Value>(bytes)
            .unwrap_or_else(|_| serde_json::json!("[invalid JSON omitted]")),
    });
    let result = (|| {
        let mut file = std::io::BufWriter::new(file);
        serde_json::to_writer_pretty(&mut file, &record)?;
        file.write_all(b"\n")?;
        file.flush()?;
        fs::rename(&tmp, dir.join("latest.json"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::log_label;

    #[tokio::test]
    async fn diagnostic_is_private_optional_and_includes_rejected_groups() {
        use super::*;
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latest.json");
        let pool = crate::open(&dir.path().join("example.sqlite"))
            .await
            .unwrap();
        let token = "a".repeat(64);
        let profiles = serde_json::from_value::<Vec<Profile>>(serde_json::json!([{
            "token": token, "steps": {"name":"Counter","alias":"trial"}
        }]))
        .unwrap();
        let request = |secret: &str, body: &str| {
            Request::post("/imports/v1/health")
                .header("Authorization", format!("Bearer {secret}"))
                .header("Content-Type", "application/json")
                .body(axum::body::Body::from(body.to_owned()))
                .unwrap()
        };
        let body = r#"{"data":{"metrics":[{"name":"step_count","units":"count","data":[{"date":"2030-04-03 00:00:00 +0200","qty":5,"source":"Counter"}]},{"name":"other","data":[]}]}}"#;
        let enabled = Some(dir.path());
        assert_eq!(
            receive_upload(&pool, &profiles, request(&token, body), None).await,
            Ok(Status::NO_CONTENT)
        );
        assert_eq!(
            receive_upload(&pool, &profiles, request(&"b".repeat(64), body), enabled).await,
            Err(Status::UNAUTHORIZED)
        );
        assert!(!path.exists());
        assert_eq!(
            receive_upload(&pool, &profiles, request(&token, body), enabled).await,
            Ok(Status::NO_CONTENT)
        );
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&token));
        assert!(text.lines().count() > 5);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let record: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(record["http_status"], 204);
        assert_eq!(
            record["payload"],
            serde_json::from_str::<serde_json::Value>(body).unwrap()
        );
        assert_eq!(
            receive_upload(&pool, &profiles, request(&token, "{}"), enabled).await,
            Err(INVALID)
        );
        let record: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(record["http_status"], 422);
        assert_eq!(record["payload"], serde_json::json!({}));
        assert_eq!(
            receive_upload(&pool, &profiles, request(&token, "broken"), enabled).await,
            Err(Status::BAD_REQUEST)
        );
        assert!(!fs::read_to_string(&path).unwrap().contains("broken"));
    }

    #[test]
    fn kilojoule_bounds_preserve_zero_and_reject_out_of_range_input() {
        use super::kcal_from_kj;
        assert_eq!(kcal_from_kj(0.0), Ok(0.0));
        assert_eq!(kcal_from_kj(0.002092), Ok(0.001));
        assert_eq!(kcal_from_kj(418_400.0), Ok(100_000.0));
        for invalid in [-1.0, 0.002091, 418_400.000_1] {
            assert!(kcal_from_kj(invalid).is_err());
        }
    }

    #[test]
    fn skipped_metric_labels_are_bounded_and_single_line() {
        assert_eq!(log_label("active_energy"), "active_energy");
        assert_eq!(log_label("vitamin_b12"), "vitamin_b12");
        for invalid in ["bad\nlabel", "private value", &"a".repeat(64)] {
            assert_eq!(log_label(invalid), "[redacted]");
        }
    }
}
