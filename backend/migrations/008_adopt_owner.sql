-- Offline adoption only. The caller begins a transaction on a prepared schema 7
-- copy with foreign keys enabled, creates main.accounts with an INTEGER PRIMARY
-- KEY named id, and inserts the chosen owner there. On the same connection,
-- temp.owner_adoption_target(account_id INTEGER NOT NULL) holds that one ID.
-- The caller drops its temp table and verifies legacy row parity, integrity,
-- and foreign keys before recording the prepared instance and schema version.
-- Roll back the transaction on any error.
CREATE TEMP TABLE owner_adoption_guard (
    valid INTEGER NOT NULL CHECK(valid = 1),
    event_sequence INTEGER
) STRICT;

INSERT INTO temp.owner_adoption_guard
SELECT (SELECT user_version FROM pragma_user_version) = 7
    AND (SELECT foreign_keys FROM pragma_foreign_keys) = 1
    AND (SELECT count(*) FROM temp.owner_adoption_target) = 1
    AND EXISTS (
        SELECT 1
        FROM main.accounts AS a
        JOIN temp.owner_adoption_target AS target ON target.account_id = a.id
    ),
    (SELECT seq FROM main.sqlite_sequence WHERE name = 'events');

CREATE TABLE days_owned (
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    day TEXT NOT NULL,
    note TEXT,
    happiness INTEGER CHECK(happiness BETWEEN 1 AND 10),
    scale INTEGER NOT NULL DEFAULT 1 REFERENCES rating_scales(id),
    PRIMARY KEY (account_id, day)
) STRICT;

CREATE TABLE habits_owned (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    name TEXT NOT NULL CHECK(length(trim(name)) > 0),
    start_day TEXT NOT NULL,
    end_day TEXT CHECK(end_day >= start_day),
    UNIQUE (account_id, id)
) STRICT;

-- Both bounds are inclusive. No row means unrecorded on an active day.
CREATE TABLE habit_outcomes_owned (
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    habit_id INTEGER NOT NULL,
    day TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK(outcome IN ('completed', 'skipped')),
    PRIMARY KEY (account_id, habit_id, day),
    FOREIGN KEY (account_id, habit_id) REFERENCES habits_owned(account_id, id)
) STRICT;

CREATE TABLE tags_owned (
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (account_id, key)
) STRICT;

CREATE TABLE day_tags_owned (
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    day TEXT NOT NULL,
    tag TEXT NOT NULL,
    PRIMARY KEY (account_id, day, tag),
    FOREIGN KEY (account_id, tag) REFERENCES tags_owned(account_id, key)
) STRICT;

CREATE TABLE questions_owned (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    wording TEXT NOT NULL,
    archived INTEGER NOT NULL DEFAULT 0,
    UNIQUE (account_id, id)
) STRICT;

CREATE TABLE question_wordings_owned (
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    question INTEGER NOT NULL,
    wording TEXT NOT NULL,
    PRIMARY KEY (account_id, question, wording),
    FOREIGN KEY (account_id, question) REFERENCES questions_owned(account_id, id)
) STRICT;

CREATE TABLE reflections_owned (
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    day TEXT NOT NULL,
    question INTEGER NOT NULL,
    wording TEXT NOT NULL,
    answer TEXT NOT NULL,
    PRIMARY KEY (account_id, question, day),
    FOREIGN KEY (account_id, question, wording)
        REFERENCES question_wordings_owned(account_id, question, wording)
) STRICT;

CREATE TABLE measurements_owned (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts(id),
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

CREATE TABLE events_owned (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    kind TEXT NOT NULL CHECK(kind IN ('event', 'period')),
    label TEXT NOT NULL CHECK(length(label) BETWEEN 1 AND 200 AND instr(label, char(0)) = 0),
    start_day TEXT NOT NULL,
    end_day TEXT CHECK(end_day >= start_day),
    CHECK(kind = 'period' OR end_day IS NULL)
) STRICT;

INSERT INTO days_owned (account_id, day, note, happiness, scale)
SELECT target.account_id, day, note, happiness, scale
FROM days CROSS JOIN temp.owner_adoption_target AS target;

INSERT INTO habits_owned (id, account_id, name, start_day, end_day)
SELECT id, target.account_id, name, start_day, end_day
FROM habits CROSS JOIN temp.owner_adoption_target AS target;

INSERT INTO habit_outcomes_owned (account_id, habit_id, day, outcome)
SELECT target.account_id, habit_id, day, outcome
FROM habit_outcomes CROSS JOIN temp.owner_adoption_target AS target;

INSERT INTO tags_owned (account_id, key, name)
SELECT target.account_id, key, name
FROM tags CROSS JOIN temp.owner_adoption_target AS target;

INSERT INTO day_tags_owned (account_id, day, tag)
SELECT target.account_id, day, tag
FROM day_tags CROSS JOIN temp.owner_adoption_target AS target;

INSERT INTO questions_owned (id, account_id, wording, archived)
SELECT id, target.account_id, wording, archived
FROM questions CROSS JOIN temp.owner_adoption_target AS target;

INSERT INTO question_wordings_owned (account_id, question, wording)
SELECT target.account_id, question, wording
FROM question_wordings CROSS JOIN temp.owner_adoption_target AS target;

INSERT INTO reflections_owned (account_id, day, question, wording, answer)
SELECT target.account_id, day, question, wording, answer
FROM reflections CROSS JOIN temp.owner_adoption_target AS target;

INSERT INTO measurements_owned (id, account_id, day, metric, amount, unit, source, observed_at, received_at, state)
SELECT id, target.account_id, day, metric, amount, unit, source, observed_at, received_at, state
FROM measurements CROSS JOIN temp.owner_adoption_target AS target;

INSERT INTO events_owned (id, account_id, kind, label, start_day, end_day)
SELECT id, target.account_id, kind, label, start_day, end_day
FROM events CROSS JOIN temp.owner_adoption_target AS target;

DROP VIEW steps;
DROP TABLE habit_outcomes;
DROP TABLE habits;
DROP TABLE day_tags;
DROP TABLE tags;
DROP TABLE reflections;
DROP TABLE question_wordings;
DROP TABLE questions;
DROP TABLE days;
DROP TABLE measurements;
DROP TABLE events;

-- Renames update the replacement foreign-key references.
ALTER TABLE days_owned RENAME TO days;
ALTER TABLE habits_owned RENAME TO habits;
ALTER TABLE habit_outcomes_owned RENAME TO habit_outcomes;
ALTER TABLE tags_owned RENAME TO tags;
ALTER TABLE day_tags_owned RENAME TO day_tags;
ALTER TABLE questions_owned RENAME TO questions;
ALTER TABLE question_wordings_owned RENAME TO question_wordings;
ALTER TABLE reflections_owned RENAME TO reflections;
ALTER TABLE measurements_owned RENAME TO measurements;
ALTER TABLE events_owned RENAME TO events;

-- An explicit ID that was later deleted still advances AUTOINCREMENT.
UPDATE main.sqlite_sequence
SET seq = max(seq, (SELECT event_sequence FROM temp.owner_adoption_guard))
WHERE name = 'events'
    AND (SELECT event_sequence FROM temp.owner_adoption_guard) IS NOT NULL;

INSERT INTO main.sqlite_sequence (name, seq)
SELECT 'events', event_sequence FROM temp.owner_adoption_guard
WHERE event_sequence IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM main.sqlite_sequence WHERE name = 'events');

CREATE INDEX reflections_by_day ON reflections(account_id, day);
CREATE INDEX events_by_start ON events(account_id, start_day);
CREATE UNIQUE INDEX current_total ON measurements(account_id, day, metric)
    WHERE state = 'current' AND metric != 'weight';
CREATE INDEX measurements_by_day ON measurements(account_id, day, metric, source, amount);
CREATE INDEX weight_instant ON measurements(account_id, unixepoch(observed_at))
    WHERE metric = 'weight';

CREATE VIEW steps AS
    SELECT account_id, day, amount AS total, unit, source, observed_at
    FROM measurements WHERE metric = 'steps' AND state = 'current';

DROP TABLE temp.owner_adoption_guard;
