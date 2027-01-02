-- Optional preference created on the first reorder, in either journal mode.
-- Habit IDs are globally unique and determine ownership through habits.
CREATE TABLE IF NOT EXISTS main.habit_order (
    habit_id INTEGER PRIMARY KEY REFERENCES habits(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position >= 0)
) STRICT;
