-- Keep earlier observations to recognize a replay even after a manual edit.
-- Amounts are whole steps, thousandths of kcal, or thousandths of kg/lb.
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
       OR (metric = 'weight' AND unit IN ('kg', 'lb') AND amount BETWEEN 1 AND 2000000))
) STRICT;

CREATE UNIQUE INDEX current_total ON measurements(day, metric)
    WHERE state = 'current' AND metric != 'weight';
CREATE INDEX measurements_by_day ON measurements(day, metric, source, amount);
CREATE INDEX weight_instant ON measurements(unixepoch(observed_at)) WHERE metric = 'weight';

INSERT INTO measurements(day, metric, amount, unit, source, complete, observed_at, state)
    SELECT day, 'steps', total, unit, source, complete, observed_at, 'current' FROM steps;
DROP TABLE steps;

-- Both existing queries see the same effective total, including explicit clears.
CREATE VIEW steps AS SELECT day, amount AS total, unit, source, complete, observed_at
    FROM measurements WHERE metric = 'steps' AND state = 'current';

PRAGMA user_version = 4;
