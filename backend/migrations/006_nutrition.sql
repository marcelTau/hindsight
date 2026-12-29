-- Extend the unit constraints while preserving reading IDs and all review history.
-- Nutrition amounts use thousandths of the displayed unit (kcal, g or mg).
DROP VIEW steps;
DROP INDEX current_total;
DROP INDEX measurements_by_day;
DROP INDEX weight_instant;
ALTER TABLE measurements RENAME TO measurements_v5;

CREATE TABLE measurements (
    id INTEGER PRIMARY KEY,
    day TEXT NOT NULL,
    metric TEXT NOT NULL,
    amount INTEGER,
    unit TEXT NOT NULL,
    source TEXT NOT NULL,
    observed_at TEXT,
    received_at TEXT,
    complete INTEGER NOT NULL CHECK(complete IN (0, 1)),
    state TEXT NOT NULL CHECK(state IN ('current', 'pending', 'retired')),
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

INSERT INTO measurements (id, day, metric, amount, unit, source, observed_at, received_at, complete, state)
    SELECT id, day, metric, amount, unit, source, observed_at, received_at, complete, state
    FROM measurements_v5;
DROP TABLE measurements_v5;

CREATE VIEW steps AS SELECT day, amount AS total, unit, source, complete, observed_at
    FROM measurements WHERE metric = 'steps' AND state = 'current';

PRAGMA user_version = 6;
