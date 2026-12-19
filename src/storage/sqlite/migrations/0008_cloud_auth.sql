CREATE TABLE admin_credential (
  id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
  phc TEXT NOT NULL CHECK (phc LIKE '$argon2id$%'),
  updated_at INTEGER NOT NULL) STRICT;

CREATE TABLE device_tokens (
  digest BLOB PRIMARY KEY NOT NULL CHECK (length(digest) = 32),
  token_id BLOB NOT NULL UNIQUE CHECK (length(token_id) = 16),
  name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 64),
  created_at INTEGER NOT NULL,
  revoked_at INTEGER) STRICT, WITHOUT ROWID;
