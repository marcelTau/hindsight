CREATE TABLE rating_scales (
    id INTEGER PRIMARY KEY,
    minimum INTEGER NOT NULL,
    maximum INTEGER NOT NULL
);
INSERT INTO rating_scales VALUES (1, 1, 10);

CREATE TABLE days (
    day TEXT PRIMARY KEY NOT NULL,
    note TEXT,
    happiness INTEGER CHECK(happiness BETWEEN 1 AND 10),
    scale INTEGER NOT NULL DEFAULT 1 REFERENCES rating_scales(id)
) STRICT;

-- A manual clear remains distinct from never having supplied a total.
CREATE TABLE steps (
    day TEXT PRIMARY KEY NOT NULL,
    total INTEGER CHECK(total BETWEEN 0 AND 2147483647),
    source TEXT NOT NULL,
    unit TEXT NOT NULL DEFAULT 'steps' CHECK(unit = 'steps'),
    complete INTEGER NOT NULL CHECK(complete IN (0, 1)),
    observed_at TEXT,
    CHECK(total IS NOT NULL OR source = 'manual')
) STRICT;
PRAGMA user_version = 1;
