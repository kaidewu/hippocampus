CREATE TABLE blobs (
  sha256 TEXT PRIMARY KEY NOT NULL CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
  mime TEXT NOT NULL,
  size INTEGER NOT NULL CHECK (size >= 0),
  created_at INTEGER NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE attachments (
  owner_id BLOB NOT NULL CHECK (length(owner_id) = 16),
  blob_sha256 TEXT NOT NULL REFERENCES blobs(sha256),
  owner TEXT NOT NULL CHECK (owner IN ('node', 'document')),
  caption TEXT,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (owner_id, blob_sha256)) STRICT, WITHOUT ROWID;
CREATE TABLE conversations (
  id BLOB PRIMARY KEY NOT NULL CHECK (length(id) = 16),
  client TEXT NOT NULL,
  external_id TEXT NOT NULL,
  title TEXT NOT NULL,
  text TEXT NOT NULL,
  project TEXT,
  started_at INTEGER,
  ended_at INTEGER,
  msg_count INTEGER CHECK (msg_count >= 0),
  raw_sha256 TEXT REFERENCES blobs(sha256),
  created_at INTEGER NOT NULL) STRICT;
