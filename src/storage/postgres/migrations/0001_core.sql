CREATE TABLE local_meta (key TEXT COLLATE "C" PRIMARY KEY NOT NULL, value TEXT NOT NULL);
CREATE TABLE nodes (
  id UUID PRIMARY KEY NOT NULL, handle TEXT COLLATE "C" NOT NULL,
  type TEXT NOT NULL, name TEXT NOT NULL, name_norm TEXT COLLATE "C" NOT NULL, summary TEXT,
  created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, deleted_at BIGINT);
CREATE UNIQUE INDEX nodes_handle ON nodes(handle);
CREATE INDEX nodes_type_norm ON nodes(type, name_norm);
CREATE TABLE node_aliases (
  node_id UUID NOT NULL REFERENCES nodes(id), alias_norm TEXT COLLATE "C" NOT NULL, alias TEXT NOT NULL,
  created_at BIGINT NOT NULL, PRIMARY KEY (node_id, alias_norm));
CREATE INDEX node_aliases_norm ON node_aliases(alias_norm);
CREATE TABLE documents (
  id UUID PRIMARY KEY NOT NULL, handle TEXT COLLATE "C" NOT NULL,
  kind TEXT NOT NULL, author TEXT NOT NULL, client TEXT NOT NULL, lang TEXT NOT NULL,
  text TEXT NOT NULL, text_hash TEXT NOT NULL, occurred_at TEXT,
  created_at BIGINT NOT NULL, deleted_at BIGINT);
CREATE UNIQUE INDEX documents_handle ON documents(handle);
CREATE TABLE node_documents (
  node_id UUID NOT NULL REFERENCES nodes(id), document_id UUID NOT NULL REFERENCES documents(id),
  created_at BIGINT NOT NULL, deleted_at BIGINT, PRIMARY KEY (node_id, document_id));
CREATE INDEX node_documents_doc ON node_documents(document_id);
CREATE TABLE edges (
  id UUID PRIMARY KEY NOT NULL,
  src_id UUID NOT NULL REFERENCES nodes(id), dst_id UUID NOT NULL REFERENCES nodes(id),
  type TEXT NOT NULL, note TEXT, source_doc_id UUID REFERENCES documents(id),
  created_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, deleted_at BIGINT);
CREATE INDEX edges_src ON edges(src_id);
CREATE INDEX edges_dst ON edges(dst_id);
CREATE TABLE changes (
  seq BIGSERIAL PRIMARY KEY,
  change_id UUID NOT NULL UNIQUE, device_id TEXT COLLATE "C" NOT NULL,
  hlc TEXT COLLATE "C" NOT NULL CHECK (length(hlc) = 19),
  entity TEXT NOT NULL, entity_id UUID NOT NULL, op TEXT NOT NULL,
  payload TEXT NOT NULL, pushed BIGINT NOT NULL DEFAULT 0);
CREATE INDEX changes_entity ON changes(entity_id);
