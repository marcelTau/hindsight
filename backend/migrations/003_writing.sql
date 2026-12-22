CREATE TABLE tags (
    key TEXT PRIMARY KEY,
    name TEXT NOT NULL
) STRICT;

CREATE TABLE day_tags (
    day TEXT NOT NULL,
    tag TEXT NOT NULL REFERENCES tags(key),
    PRIMARY KEY (day, tag)
) STRICT;

CREATE TABLE questions (
    id INTEGER PRIMARY KEY,
    wording TEXT NOT NULL,
    archived INTEGER NOT NULL DEFAULT 0
) STRICT;

INSERT INTO questions (wording) VALUES
    ('What surprised you?'),
    ('What would you try again?');

-- Keep earlier choices valid for drafts open during a rename.
CREATE TABLE question_wordings (
    question INTEGER NOT NULL REFERENCES questions(id),
    wording TEXT NOT NULL,
    PRIMARY KEY (question, wording)
) STRICT;

INSERT INTO question_wordings SELECT id, wording FROM questions;

CREATE TABLE reflections (
    day TEXT NOT NULL,
    question INTEGER NOT NULL,
    wording TEXT NOT NULL,
    answer TEXT NOT NULL,
    PRIMARY KEY (question, day),
    FOREIGN KEY (question, wording) REFERENCES question_wordings(question, wording)
) STRICT;
CREATE INDEX reflections_by_day ON reflections(day);

PRAGMA user_version = 3;
