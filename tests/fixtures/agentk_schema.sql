CREATE TABLE alembic_version (
	version_num VARCHAR(32) NOT NULL, 
	CONSTRAINT alembic_version_pkc PRIMARY KEY (version_num)
);
CREATE TABLE documents (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL DEFAULT 'reflection'
    CONSTRAINT ck_documents_kind CHECK (kind IN ('reflection','journal','conversation','analysis')),
  text TEXT NOT NULL,
  occurred_at TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE edge_types (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  description TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE "edges" (
  id INTEGER PRIMARY KEY,
  src_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
  dst_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
  type_id INTEGER NOT NULL REFERENCES edge_types(id),
  note TEXT,
  confidence REAL NOT NULL DEFAULT 1.0
    CONSTRAINT ck_edges_confidence CHECK (confidence BETWEEN 0 AND 1),
  occurred_at TEXT,
  source_doc_id INTEGER REFERENCES documents(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  valid_from TEXT NOT NULL DEFAULT (date('now'))
    CONSTRAINT ck_edges_valid_from CHECK (
      valid_from GLOB '[0-9][0-9][0-9][0-9]'
      OR valid_from GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]'
      OR valid_from GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  valid_until TEXT
    CONSTRAINT ck_edges_valid_until CHECK (
      valid_until IS NULL
      OR valid_until GLOB '[0-9][0-9][0-9][0-9]'
      OR valid_until GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]'
      OR valid_until GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]')
);
CREATE TABLE node_document (
  node_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  PRIMARY KEY (node_id, document_id)
);
CREATE TABLE node_types (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  color TEXT,
  icon TEXT,
  description TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE nodes (
  id INTEGER PRIMARY KEY,
  type_id INTEGER NOT NULL REFERENCES node_types(id),
  canonical_name TEXT NOT NULL,
  aliases TEXT,
  summary TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  updated_at TEXT NOT NULL DEFAULT (datetime('now')),
  name_norm TEXT NOT NULL DEFAULT '',
  alias_norm TEXT NOT NULL DEFAULT '',
  CONSTRAINT uq_nodes_type_name UNIQUE (type_id, canonical_name)
);
CREATE TABLE persona_sections (
  key TEXT PRIMARY KEY CHECK (key IN
    ('identity','ideology_values','tastes_likes','dislikes_boundaries','communication_patterns')),
  title TEXT NOT NULL,
  content_markdown TEXT NOT NULL DEFAULT '',
  source_doc_ids_json TEXT NOT NULL DEFAULT '[]',
  updated_by TEXT,
  updated_at TEXT NOT NULL DEFAULT (datetime('now')),
  revision INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE translation_originals (
  kind TEXT NOT NULL
    CONSTRAINT ck_translation_originals_kind CHECK (kind IN ('node','document','edge')),
  row_id INTEGER NOT NULL,
  field TEXT NOT NULL,
  source_lang TEXT NOT NULL,
  text TEXT NOT NULL,
  PRIMARY KEY (kind, row_id, field)
);
CREATE TABLE user_profile (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  name TEXT,
  birth_date TEXT CHECK (birth_date IS NULL
    OR birth_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  birthplace TEXT,
  nationality TEXT,
  about TEXT,
  traits_json TEXT NOT NULL DEFAULT '[]',
  talk_to_me TEXT,
  onboarding_state TEXT NOT NULL DEFAULT 'pending'
    CHECK (onboarding_state IN ('pending','completed','skipped')),
  updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE blobs (
  sha256 TEXT PRIMARY KEY
    CONSTRAINT ck_blobs_sha256 CHECK (length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'),
  mime TEXT NOT NULL,
  ext TEXT NOT NULL
    CONSTRAINT ck_blobs_ext CHECK (length(ext) BETWEEN 1 AND 5 AND ext NOT GLOB '*[^a-z0-9]*'),
  size_bytes INTEGER NOT NULL CONSTRAINT ck_blobs_size CHECK (size_bytes > 0),
  retention TEXT NOT NULL
    CONSTRAINT ck_blobs_retention CHECK (retention IN ('permanent','ephemeral')),
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  expires_at TEXT,
  CONSTRAINT ck_blobs_expiry CHECK (
    (retention = 'permanent' AND expires_at IS NULL)
    OR (retention = 'ephemeral' AND expires_at IS NOT NULL))
);
CREATE INDEX idx_blobs_expiry ON blobs(expires_at) WHERE retention = 'ephemeral';
CREATE TABLE node_attachment (
  node_id INTEGER NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
  sha256 TEXT NOT NULL REFERENCES blobs(sha256) ON DELETE RESTRICT,
  caption TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  PRIMARY KEY (node_id, sha256)
);
CREATE INDEX idx_node_attachment_blob ON node_attachment(sha256);
CREATE TABLE document_attachment (
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  sha256 TEXT NOT NULL REFERENCES blobs(sha256) ON DELETE RESTRICT,
  caption TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  PRIMARY KEY (document_id, sha256)
);
CREATE INDEX idx_document_attachment_blob ON document_attachment(sha256);
CREATE TABLE conversations (
  id INTEGER PRIMARY KEY,
  source TEXT NOT NULL,
  title TEXT NOT NULL,
  content TEXT NOT NULL,
  project TEXT,
  external_id TEXT,
  session_id TEXT,
  started_at TEXT,
  ended_at TEXT,
  msg_count INTEGER,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  CONSTRAINT uq_conversations_source_extid UNIQUE (source, external_id)
);
CREATE INDEX idx_conversations_source ON conversations(source);
CREATE INDEX idx_conversations_project ON conversations(project);
