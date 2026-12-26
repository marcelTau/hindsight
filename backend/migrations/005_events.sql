CREATE TABLE events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK(kind IN ('event', 'period')),
    label TEXT NOT NULL CHECK(length(label) BETWEEN 1 AND 200 AND instr(label, char(0)) = 0),
    start_day TEXT NOT NULL,
    end_day TEXT CHECK(end_day >= start_day),
    CHECK(kind = 'period' OR end_day IS NULL)
) STRICT;

CREATE INDEX events_by_start ON events(start_day);

PRAGMA user_version = 5;
