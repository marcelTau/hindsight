use chrono::DateTime;
use sqlx::{SqliteConnection, SqlitePool};

/// Normalized input from a trusted source adapter. Daily timestamps are interval
/// starts. Neither those nor receipt times give an ordering of corrections.
#[derive(Clone, Copy)]
pub struct Sample<'a> {
    pub metric: &'a str,
    pub value: f64,
    pub unit: &'a str,
    pub source: &'a str,
    pub observed_at: &'a str,
}

pub(super) fn amount(metric: &str, unit: &str, value: f64) -> Option<i64> {
    let max = match (metric, unit) {
        ("steps", "steps") if value.fract() == 0.0 => {
            return (0.0..=i32::MAX as f64)
                .contains(&value)
                .then_some(value as i64);
        }
        ("energy", "kcal") | ("protein", "g") | ("caffeine", "mg") => 100_000.0,
        ("weight", "kg" | "lb") if value > 0.0 => 2_000.0,
        _ => return None,
    };
    if !(0.0..=max).contains(&value) {
        return None;
    }
    // Compare in the original unit. A decimal half-step such as 1.0005
    // can land just below the tie when multiplied by 1000 in binary.
    let lower = (value * 1000.0).floor();
    let scaled = lower as i64 + i64::from(value >= (lower + 0.5) / 1000.0);
    (value == 0.0 || scaled > 0).then_some(scaled)
}

pub(super) fn local_day(time: &str, daily: bool) -> Option<&str> {
    let parsed = DateTime::parse_from_rfc3339(time).ok()?;
    let day = time.get(..10)?;
    if parsed.offset().local_minus_utc().abs() > 14 * 3600 {
        return None;
    }
    if parsed.format("%Y-%m-%dT%H:%M:%S%:z").to_string() != time
        || crate::date(day, "day").is_err()
        || time.get(17..19)? == "60"
        || (daily && time.get(11..19)? != "00:00:00")
    {
        return None;
    }
    Some(day)
}

#[derive(Debug)]
pub enum ImportError {
    Invalid,
    Storage,
}
impl From<sqlx::Error> for ImportError {
    fn from(_: sqlx::Error) -> Self {
        Self::Storage
    }
}

/// Apply a validated batch atomically. The adapter handles authentication,
/// metric selection and conversion of wire timestamps to RFC3339 with ±HH:MM.
pub async fn import(pool: &SqlitePool, samples: &[Sample<'_>]) -> Result<(), ImportError> {
    import_batch(pool, samples, None).await
}

pub(super) async fn import_batch(
    pool: &SqlitePool,
    samples: &[Sample<'_>],
    covered: Option<&str>,
) -> Result<(), ImportError> {
    let mut tx = pool.begin().await?;
    let mut totals = std::collections::HashSet::new();
    let received: String = sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')")
        .fetch_one(&mut *tx)
        .await?;
    for &Sample {
        metric,
        unit,
        source,
        observed_at,
        value,
    } in samples
    {
        let daily = metric != "weight";
        let average = metric == "daily_weight";
        let metric = if average { "weight" } else { metric };
        let day = local_day(observed_at, daily).ok_or(ImportError::Invalid)?;
        let amount = amount(metric, unit, value).ok_or(ImportError::Invalid)?;
        if source.is_empty()
            || source != source.trim()
            || source.chars().any(char::is_control)
            || source.len() > 64
            || source == "manual"
            || (daily && !totals.insert((day, metric)))
        {
            return Err(ImportError::Invalid);
        }

        // Match a weight by instant even if the offset changed on a repeat.
        let key = if average {
            "day = ? AND observed_at IS NULL"
        } else if daily {
            "day = ?"
        } else {
            "unixepoch(observed_at) = unixepoch(?)"
        };
        let repeated = sqlx::query(&format!(
            "UPDATE measurements SET received_at = ?
             WHERE metric = ? AND source = ? AND unit = ? AND amount = ? AND {key}"
        ))
        .bind(&received)
        .bind(metric)
        .bind(source)
        .bind(unit)
        .bind(amount)
        .bind(if daily { day } else { observed_at })
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if repeated > 0 {
            // A previous receiver may already have queued this running total.
            if daily && !average {
                advance_total(&mut tx, day, metric, source, amount).await?;
            }
            continue;
        }

        let conflict: bool = if average {
            // A summary has a local day, never an invented weigh-in time.
            // Only supersede an active summary from this feed. Keep manual
            // edits, clears and individual readings protected across retries.
            let prior: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM measurements WHERE day=? AND metric='weight')",
            )
            .bind(day)
            .fetch_one(&mut *tx)
            .await?;
            let replaced = sqlx::query(
                "UPDATE measurements SET state='retired'
                 WHERE day=? AND metric='weight' AND state='current'
                   AND source=? AND observed_at IS NULL AND received_at IS NOT NULL",
            )
            .bind(day)
            .bind(source)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            prior && replaced == 0
        } else if daily {
            sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM measurements
                WHERE day = ? AND metric = ? AND state = 'current')",
            )
            .bind(day)
            .bind(metric)
            .fetch_one(&mut *tx)
            .await?
        } else {
            // A manual reading without a time could refer to any weigh-in that day.
            sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM measurements
                WHERE metric = 'weight' AND (unixepoch(observed_at) = unixepoch(?)
                OR (day = ? AND observed_at IS NULL)))",
            )
            .bind(observed_at)
            .bind(day)
            .fetch_one(&mut *tx)
            .await?
        };
        sqlx::query(
            "INSERT INTO measurements
            (day,metric,amount,unit,source,observed_at,received_at,complete,state)
            VALUES(?,?,?,?,?,?,?,?,?)",
        )
        .bind(day)
        .bind(metric)
        .bind(amount)
        .bind(unit)
        .bind(source)
        .bind((!average).then_some(observed_at))
        .bind(&received)
        .bind(metric == "weight")
        .bind(if conflict { "pending" } else { "current" })
        .execute(&mut *tx)
        .await?;
        if conflict && daily && !average {
            advance_total(&mut tx, day, metric, source, amount).await?;
        }
    }
    // Finalize only a matching current import after processing increases and
    // replays. Never promote missing, manual, cleared or disputed readings.
    if let Some(day) = covered {
        for sample in samples {
            if total_unit(sample.metric).is_none()
                || local_day(sample.observed_at, true) != Some(day)
            {
                continue;
            }
            sqlx::query("UPDATE measurements SET complete=1
                WHERE day=? AND metric=? AND source=? AND amount=? AND state='current'
                  AND complete=0 AND received_at IS NOT NULL
                  AND NOT EXISTS (SELECT 1 FROM measurements p
                    WHERE p.day=measurements.day AND p.metric=measurements.metric AND p.state='pending')")
                .bind(day).bind(sample.metric).bind(sample.source)
                .bind(amount(sample.metric,sample.unit,sample.value).ok_or(ImportError::Invalid)?)
                .execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

// A running count can advance without treating receipt time as export time.
// Only consider the submitted candidate. Never resurrect a retired reading.
async fn advance_total(
    db: &mut SqliteConnection,
    day: &str,
    metric: &str,
    source: &str,
    amount: i64,
) -> Result<(), sqlx::Error> {
    let pair: Option<(i64, i64, i64)> = sqlx::query_as(
        "SELECT c.id, c.amount, p.id FROM measurements c
         JOIN measurements p USING(day, metric, source)
         WHERE c.day=? AND c.metric=? AND c.source=?
           AND c.state='current' AND c.complete=0 AND c.received_at IS NOT NULL
           AND p.state='pending' AND p.id>c.id AND p.amount=? AND p.amount>c.amount",
    )
    .bind(day)
    .bind(metric)
    .bind(source)
    .bind(amount)
    .fetch_optional(&mut *db)
    .await?;
    let Some((current, previous, candidate)) = pair else {
        return Ok(());
    };
    // Retain snapshots for replay detection, including superseded increases
    // queued by older receivers. Keep downward corrections available for review.
    sqlx::query(
        "UPDATE measurements SET state='retired'
         WHERE id=? OR (day=? AND metric=? AND source=? AND state='pending'
           AND id>? AND amount>? AND amount<?)",
    )
    .bind(current)
    .bind(day)
    .bind(metric)
    .bind(source)
    .bind(current)
    .bind(previous)
    .bind(amount)
    .execute(&mut *db)
    .await?;
    sqlx::query("UPDATE measurements SET state='current' WHERE id=?")
        .bind(candidate)
        .execute(db)
        .await?;
    Ok(())
}

pub(super) fn total_unit(metric: &str) -> Option<&'static str> {
    match metric {
        "steps" => Some("steps"),
        "energy" => Some("kcal"),
        "protein" => Some("g"),
        "caffeine" => Some("mg"),
        _ => None,
    }
}

pub(super) async fn manual_total(
    db: &mut SqliteConnection,
    day: &str,
    metric: &str,
    amount: Option<i64>,
    complete: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE measurements SET state = 'retired'
        WHERE day = ? AND metric = ? AND state = 'current'",
    )
    .bind(day)
    .bind(metric)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "INSERT INTO measurements(day,metric,amount,unit,source,complete,state)
        VALUES(?,?,?,?,'manual',?,'current')",
    )
    .bind(day)
    .bind(metric)
    .bind(amount)
    .bind(total_unit(metric))
    .bind(complete && amount.is_some())
    .execute(db)
    .await?;
    Ok(())
}
