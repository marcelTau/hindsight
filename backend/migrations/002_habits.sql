CREATE TABLE habits (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL CHECK(length(trim(name)) > 0),
    start_day TEXT NOT NULL,
    end_day TEXT CHECK(end_day >= start_day)
) STRICT;

-- Both bounds are inclusive. No row means unrecorded on an active day.
CREATE TABLE habit_outcomes (
    habit_id INTEGER NOT NULL REFERENCES habits(id),
    day TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK(outcome IN ('completed', 'skipped')),
    PRIMARY KEY (habit_id, day)
) STRICT;

PRAGMA user_version = 2;
