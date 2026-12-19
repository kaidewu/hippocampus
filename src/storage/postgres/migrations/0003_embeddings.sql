CREATE TABLE embeddings (
  owner_id UUID NOT NULL,
  chunk BIGINT NOT NULL CHECK (chunk >= 0),
  owner TEXT NOT NULL CHECK (owner IN ('node', 'doc')),
  start_char BIGINT NOT NULL, end_char BIGINT NOT NULL,
  content_hash TEXT NOT NULL, index_version TEXT NOT NULL,
  vector BYTEA NOT NULL CHECK (octet_length(vector) = 1536),
  PRIMARY KEY (owner_id, chunk));
