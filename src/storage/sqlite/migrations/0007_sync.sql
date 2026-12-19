CREATE TABLE node_redirects (
  loser_id BLOB PRIMARY KEY NOT NULL REFERENCES nodes(id),
  survivor_id BLOB NOT NULL REFERENCES nodes(id),
  CHECK (loser_id <> survivor_id)) STRICT, WITHOUT ROWID;
CREATE INDEX node_redirects_survivor ON node_redirects(survivor_id);
CREATE TABLE tombstones (
  entity_id BLOB PRIMARY KEY NOT NULL CHECK (length(entity_id) = 16)) STRICT, WITHOUT ROWID;
CREATE TABLE stamps (
  key BLOB NOT NULL CHECK (length(key) = 16),
  field TEXT NOT NULL,
  hlc TEXT NOT NULL CHECK (length(hlc) = 19),
  device_id TEXT NOT NULL,
  PRIMARY KEY (key, field)) STRICT, WITHOUT ROWID;

CREATE TRIGGER node_aliases_fts_au AFTER UPDATE ON node_aliases BEGIN
  DELETE FROM node_fts WHERE node_id = new.node_id;
  INSERT INTO node_fts (name, aliases, summary, node_id)
  SELECT n.name,
         coalesce((SELECT group_concat(alias, ' ') FROM node_aliases WHERE node_id = n.id), ''),
         coalesce(n.summary, ''), n.id
  FROM nodes n WHERE n.id = new.node_id AND n.deleted_at IS NULL;
END;
CREATE TRIGGER node_aliases_fts_ad AFTER DELETE ON node_aliases BEGIN
  DELETE FROM node_fts WHERE node_id = old.node_id;
  INSERT INTO node_fts (name, aliases, summary, node_id)
  SELECT n.name,
         coalesce((SELECT group_concat(alias, ' ') FROM node_aliases WHERE node_id = n.id), ''),
         coalesce(n.summary, ''), n.id
  FROM nodes n WHERE n.id = old.node_id AND n.deleted_at IS NULL;
END;
CREATE TRIGGER nodes_fts_ad AFTER DELETE ON nodes BEGIN
  DELETE FROM node_fts WHERE node_id = old.id;
END;
CREATE TRIGGER documents_fts_ad AFTER DELETE ON documents BEGIN
  DELETE FROM doc_fts WHERE doc_id = old.id;
END;

INSERT INTO stamps (key, field, hlc, device_id)
SELECT entity_id, CASE WHEN entity = 'node' THEN 'summary' ELSE 'note' END, hlc, device_id
FROM changes
WHERE (entity = 'node' AND op = 'create' AND json_extract(payload, '$.summary') IS NOT NULL)
   OR (entity = 'node' AND op = 'update' AND json_extract(payload, '$.set.summary') IS NOT NULL)
   OR (entity = 'edge' AND op = 'create' AND json_extract(payload, '$.note') IS NOT NULL)
   OR (entity = 'edge' AND op = 'update' AND json_extract(payload, '$.set.note') IS NOT NULL)
ON CONFLICT (key, field) DO UPDATE SET hlc = excluded.hlc, device_id = excluded.device_id
WHERE excluded.hlc > stamps.hlc OR (excluded.hlc = stamps.hlc AND excluded.device_id > stamps.device_id);

INSERT INTO stamps (key, field, hlc, device_id)
SELECT entity_id,
       CASE entity WHEN 'persona' THEN 'content' WHEN 'conversation' THEN 'row'
         ELSE 'original:' || json_extract(payload, '$.field') END,
       hlc, device_id
FROM changes WHERE op = 'set' AND entity IN ('persona', 'conversation', 'original')
ON CONFLICT (key, field) DO UPDATE SET hlc = excluded.hlc, device_id = excluded.device_id
WHERE excluded.hlc > stamps.hlc OR (excluded.hlc = stamps.hlc AND excluded.device_id > stamps.device_id);

INSERT INTO stamps (key, field, hlc, device_id)
SELECT entity_id, 'create', hlc, device_id
FROM changes WHERE op = 'create' AND entity IN ('document', 'blob', 'edge')
ON CONFLICT (key, field) DO UPDATE SET hlc = excluded.hlc, device_id = excluded.device_id
WHERE excluded.hlc < stamps.hlc OR (excluded.hlc = stamps.hlc AND excluded.device_id < stamps.device_id);
