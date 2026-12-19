CREATE TABLE local_meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;
CREATE TABLE nodes (
  id BLOB PRIMARY KEY NOT NULL CHECK (length(id) = 16), handle TEXT NOT NULL,
  type TEXT NOT NULL, name TEXT NOT NULL, name_norm TEXT NOT NULL, summary TEXT,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER) STRICT;
CREATE UNIQUE INDEX nodes_handle ON nodes(handle);
CREATE INDEX nodes_type_norm ON nodes(type, name_norm);
CREATE TABLE node_aliases (
  node_id BLOB NOT NULL REFERENCES nodes(id), alias_norm TEXT NOT NULL, alias TEXT NOT NULL,
  created_at INTEGER NOT NULL, PRIMARY KEY (node_id, alias_norm)) STRICT, WITHOUT ROWID;
CREATE INDEX node_aliases_norm ON node_aliases(alias_norm);
CREATE TABLE documents (
  id BLOB PRIMARY KEY NOT NULL CHECK (length(id) = 16), handle TEXT NOT NULL,
  kind TEXT NOT NULL, author TEXT NOT NULL, client TEXT NOT NULL, lang TEXT NOT NULL,
  text TEXT NOT NULL, text_hash TEXT NOT NULL, occurred_at TEXT,
  created_at INTEGER NOT NULL, deleted_at INTEGER) STRICT;
CREATE UNIQUE INDEX documents_handle ON documents(handle);
CREATE TABLE node_documents (
  node_id BLOB NOT NULL REFERENCES nodes(id), document_id BLOB NOT NULL REFERENCES documents(id),
  created_at INTEGER NOT NULL, deleted_at INTEGER, PRIMARY KEY (node_id, document_id)) STRICT, WITHOUT ROWID;
CREATE INDEX node_documents_doc ON node_documents(document_id);
CREATE TABLE edges (
  id BLOB PRIMARY KEY NOT NULL CHECK (length(id) = 16),
  src_id BLOB NOT NULL REFERENCES nodes(id), dst_id BLOB NOT NULL REFERENCES nodes(id),
  type TEXT NOT NULL, note TEXT, source_doc_id BLOB REFERENCES documents(id),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER) STRICT;
CREATE INDEX edges_src ON edges(src_id);
CREATE INDEX edges_dst ON edges(dst_id);
CREATE TABLE changes (
  seq INTEGER PRIMARY KEY,
  change_id BLOB NOT NULL UNIQUE, device_id TEXT NOT NULL, hlc TEXT NOT NULL,
  entity TEXT NOT NULL, entity_id BLOB NOT NULL, op TEXT NOT NULL,
  payload TEXT NOT NULL, pushed INTEGER NOT NULL DEFAULT 0) STRICT;
CREATE INDEX changes_entity ON changes(entity_id);
