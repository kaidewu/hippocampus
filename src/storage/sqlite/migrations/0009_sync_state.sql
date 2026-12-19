CREATE TABLE sync_state (
  id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
  pull_cursor INTEGER NOT NULL DEFAULT 0 CHECK (pull_cursor >= 0)) STRICT;
INSERT INTO sync_state (id) VALUES (1);
CREATE INDEX changes_unpushed ON changes(seq) WHERE pushed = 0;
