CREATE TABLE embeddings (
  owner_id BLOB NOT NULL CHECK (length(owner_id) = 16),
  chunk INTEGER NOT NULL CHECK (chunk >= 0),
  owner TEXT NOT NULL CHECK (owner IN ('node', 'doc')),
  start_char INTEGER NOT NULL, end_char INTEGER NOT NULL,
  content_hash TEXT NOT NULL, index_version TEXT NOT NULL,
  vector BLOB NOT NULL CHECK (length(vector) = 1536),
  PRIMARY KEY (owner_id, chunk)) STRICT;
