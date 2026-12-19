CREATE TABLE admin_credential (
  id BIGINT PRIMARY KEY NOT NULL CHECK (id = 1),
  phc TEXT NOT NULL CHECK (phc LIKE '$argon2id$%'),
  updated_at BIGINT NOT NULL);

CREATE TABLE device_tokens (
  digest BYTEA PRIMARY KEY NOT NULL CHECK (octet_length(digest) = 32),
  token_id UUID NOT NULL UNIQUE,
  name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 64),
  created_at BIGINT NOT NULL,
  revoked_at BIGINT);
