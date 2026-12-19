CREATE TABLE originals (
  entity_id BLOB NOT NULL CHECK (length(entity_id) = 16),
  field TEXT NOT NULL CHECK (field IN ('name', 'summary', 'note', 'note_merged', 'text')),
  entity TEXT NOT NULL CHECK (entity IN ('node', 'edge', 'document')),
  lang TEXT NOT NULL,
  text TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (entity_id, field)) STRICT, WITHOUT ROWID;
