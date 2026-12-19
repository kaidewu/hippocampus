CREATE TABLE originals (
  entity_id UUID NOT NULL,
  field TEXT COLLATE "C" NOT NULL CHECK (field IN ('name', 'summary', 'note', 'note_merged', 'text')),
  entity TEXT NOT NULL CHECK (entity IN ('node', 'edge', 'document')),
  lang TEXT NOT NULL,
  text TEXT NOT NULL,
  created_at BIGINT NOT NULL,
  PRIMARY KEY (entity_id, field));
