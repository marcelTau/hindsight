-- Keep the full history. Old receipt timestamps were updated by replays,
-- so insertion order is the reliable order for resolving open candidates.
DROP VIEW steps;
DROP INDEX current_total;
DROP INDEX measurements_by_day;
DROP INDEX weight_instant;
ALTER TABLE measurements RENAME TO measurements_v6;

CREATE TABLE measurements (
    id INTEGER PRIMARY KEY,
    day TEXT NOT NULL,
    metric TEXT NOT NULL,
    amount INTEGER,
    unit TEXT NOT NULL,
    source TEXT NOT NULL,
    observed_at TEXT,
    received_at TEXT,
    state TEXT NOT NULL CHECK(state IN ('current', 'retired')),
    CHECK(amount IS NOT NULL OR (source = 'manual' AND metric != 'weight')),
    CHECK((metric = 'steps' AND unit = 'steps' AND amount BETWEEN 0 AND 2147483647)
       OR (metric = 'energy' AND unit = 'kcal' AND amount BETWEEN 0 AND 100000000)
       OR (metric = 'protein' AND unit = 'g' AND amount BETWEEN 0 AND 100000000)
       OR (metric = 'caffeine' AND unit = 'mg' AND amount BETWEEN 0 AND 100000000)
       OR (metric = 'weight' AND unit IN ('kg', 'lb') AND amount BETWEEN 1 AND 2000000))
) STRICT;

CREATE UNIQUE INDEX current_total ON measurements(day, metric)
    WHERE state = 'current' AND metric != 'weight';
CREATE INDEX measurements_by_day ON measurements(day, metric, source, amount);
CREATE INDEX weight_instant ON measurements(unixepoch(observed_at)) WHERE metric = 'weight';

WITH active AS (
    SELECT *, observed_at IS NULL AND source != 'manual' AS summary,
           max(id) OVER (PARTITION BY day, metric) AS newest,
           max(id) FILTER (WHERE observed_at IS NULL AND source != 'manual')
               OVER (PARTITION BY day, metric) AS newest_summary,
           max(id) OVER (PARTITION BY metric, unixepoch(observed_at)) AS newest_instant
    FROM measurements_v6 WHERE state != 'retired'
), latest AS (
    SELECT id FROM active WHERE CASE
        WHEN metric != 'weight' OR summary THEN id = newest
        ELSE (newest_summary IS NULL OR id > newest_summary)
             AND (observed_at IS NULL OR id = newest_instant)
    END
)
INSERT INTO measurements (id, day, metric, amount, unit, source, observed_at, received_at, state)
    SELECT id, day, metric, amount, unit, source, observed_at, received_at,
           CASE WHEN id IN (SELECT id FROM latest) THEN 'current' ELSE 'retired' END
    FROM measurements_v6;
DROP TABLE measurements_v6;

CREATE VIEW steps AS SELECT day, amount AS total, unit, source, observed_at
    FROM measurements WHERE metric = 'steps' AND state = 'current';

PRAGMA user_version = 7;
