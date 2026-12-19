CREATE TABLE blobs (
  sha256 TEXT COLLATE "C" PRIMARY KEY NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
  mime TEXT NOT NULL,
  size BIGINT NOT NULL CHECK (size >= 0),
  created_at BIGINT NOT NULL);
CREATE TABLE attachments (
  owner_id UUID NOT NULL,
  blob_sha256 TEXT COLLATE "C" NOT NULL REFERENCES blobs(sha256),
  owner TEXT NOT NULL CHECK (owner IN ('node', 'document')),
  caption TEXT,
  created_at BIGINT NOT NULL,
  PRIMARY KEY (owner_id, blob_sha256));
CREATE TABLE conversations (
  id UUID PRIMARY KEY NOT NULL,
  client TEXT NOT NULL,
  external_id TEXT NOT NULL,
  title TEXT NOT NULL,
  text TEXT NOT NULL,
  project TEXT,
  started_at BIGINT,
  ended_at BIGINT,
  msg_count BIGINT CHECK (msg_count >= 0),
  raw_sha256 TEXT COLLATE "C" REFERENCES blobs(sha256),
  created_at BIGINT NOT NULL);
