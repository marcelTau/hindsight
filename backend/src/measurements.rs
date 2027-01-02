use crate::journal_access::Scope;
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
    let mut tx = pool.begin().await?;
    import_scoped(&mut tx, Scope::Legacy, samples).await?;
    tx.commit().await?;
    Ok(())
}

/// Apply readings within the authenticated import caller's transaction.
pub(super) async fn import_scoped(
    db: &mut SqliteConnection,
    scope: Scope,
    samples: &[Sample<'_>],
) -> Result<(), ImportError> {
    let mut totals = std::collections::HashSet::new();
    let received: String = sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')")
        .fetch_one(&mut *db)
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
        let account_filter = match scope {
            Scope::Legacy => "",
            Scope::Household(_) => " AND account_id = ?",
        };
        let update_repeat = format!(
            "UPDATE measurements SET received_at = ?
             WHERE state='current' AND metric = ? AND source = ? AND unit = ? AND amount = ?
             AND {key}{account_filter}"
        );
        let query = sqlx::query(&update_repeat)
            .bind(&received)
            .bind(metric)
            .bind(source)
            .bind(unit)
            .bind(amount)
            .bind(if daily { day } else { observed_at });
        let repeated = match scope {
            Scope::Legacy => query,
            Scope::Household(account) => query.bind(account),
        }
        .execute(&mut *db)
        .await?
        .rows_affected();
        if repeated > 0 {
            continue;
        }
        // A daily average covers the entire day. Individual samples instead
        // replace only the same instant and any superseded daily summary.
        if daily {
            retire_day(db, scope, day, metric).await?;
        } else {
            retire_weight_slot(db, scope, day, Some(observed_at)).await?;
        }
        match scope {
            Scope::Legacy => sqlx::query(
                "INSERT INTO measurements(day,metric,amount,unit,source,observed_at,received_at,state)
                 VALUES(?,?,?,?,?,?,?,'current')",
            ),
            Scope::Household(account) => sqlx::query(
                "INSERT INTO measurements
                 (account_id,day,metric,amount,unit,source,observed_at,received_at,state)
                 VALUES(?,?,?,?,?,?,?,?,'current')",
            )
            .bind(account),
        }
        .bind(day)
        .bind(metric)
        .bind(amount)
        .bind(unit)
        .bind(source)
        .bind((!average).then_some(observed_at))
        .bind(&received)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

pub(super) async fn retire_weight_slot(
    db: &mut SqliteConnection,
    scope: Scope,
    day: &str,
    time: Option<&str>,
) -> Result<(), sqlx::Error> {
    match scope {
        Scope::Legacy => sqlx::query(
            "UPDATE measurements SET state='retired'
             WHERE metric='weight' AND state='current' AND
             ((day=? AND observed_at IS NULL AND source!='manual')
              OR unixepoch(observed_at)=unixepoch(?))",
        ),
        Scope::Household(account) => sqlx::query(
            "UPDATE measurements SET state='retired'
             WHERE account_id=? AND metric='weight' AND state='current' AND
             ((day=? AND observed_at IS NULL AND source!='manual')
              OR unixepoch(observed_at)=unixepoch(?))",
        )
        .bind(account),
    }
    .bind(day)
    .bind(time)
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

async fn retire_day(
    db: &mut SqliteConnection,
    scope: Scope,
    day: &str,
    metric: &str,
) -> Result<(), sqlx::Error> {
    match scope {
        Scope::Legacy => sqlx::query(
            "UPDATE measurements SET state='retired'
             WHERE day=? AND metric=? AND state='current'",
        ),
        Scope::Household(account) => sqlx::query(
            "UPDATE measurements SET state='retired'
             WHERE account_id=? AND day=? AND metric=? AND state='current'",
        )
        .bind(account),
    }
    .bind(day)
    .bind(metric)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn manual_total_scoped(
    db: &mut SqliteConnection,
    scope: Scope,
    day: &str,
    metric: &str,
    amount: Option<i64>,
) -> Result<(), sqlx::Error> {
    let unchanged: bool = match scope {
        Scope::Legacy => sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM measurements
             WHERE day=? AND metric=? AND state='current' AND source='manual' AND amount IS ?)",
        ),
        Scope::Household(account) => sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM measurements WHERE account_id=?
             AND day=? AND metric=? AND state='current' AND source='manual' AND amount IS ?)",
        )
        .bind(account),
    }
    .bind(day)
    .bind(metric)
    .bind(amount)
    .fetch_one(&mut *db)
    .await?;
    if unchanged {
        return Ok(());
    }
    retire_day(db, scope, day, metric).await?;
    match scope {
        Scope::Legacy => sqlx::query(
            "INSERT INTO measurements(day,metric,amount,unit,source,state)
             VALUES(?,?,?,?,'manual','current')",
        ),
        Scope::Household(account) => sqlx::query(
            "INSERT INTO measurements(account_id,day,metric,amount,unit,source,state)
             VALUES(?,?,?,?,?,'manual','current')",
        )
        .bind(account),
    }
    .bind(day)
    .bind(metric)
    .bind(amount)
    .bind(total_unit(metric))
    .execute(db)
    .await?;
    Ok(())
}
