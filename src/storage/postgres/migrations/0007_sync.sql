CREATE TABLE node_redirects (
  loser_id UUID PRIMARY KEY NOT NULL REFERENCES nodes(id),
  survivor_id UUID NOT NULL REFERENCES nodes(id),
  CHECK (loser_id <> survivor_id));
CREATE INDEX node_redirects_survivor ON node_redirects(survivor_id);
CREATE TABLE tombstones (entity_id UUID PRIMARY KEY NOT NULL);
CREATE TABLE stamps (
  key UUID NOT NULL,
  field TEXT COLLATE "C" NOT NULL,
  hlc TEXT COLLATE "C" NOT NULL CHECK (length(hlc) = 19),
  device_id TEXT COLLATE "C" NOT NULL,
  PRIMARY KEY (key, field));

-- PostgreSQL upserts cannot update the same key twice in one statement.
WITH candidates AS (
  SELECT entity_id, CASE WHEN entity = 'node' THEN 'summary' ELSE 'note' END AS field,
         hlc, device_id
  FROM changes
  WHERE (entity = 'node' AND op = 'create' AND (payload::jsonb #>> '{summary}') IS NOT NULL)
     OR (entity = 'node' AND op = 'update' AND (payload::jsonb #>> '{set,summary}') IS NOT NULL)
     OR (entity = 'edge' AND op = 'create' AND (payload::jsonb #>> '{note}') IS NOT NULL)
     OR (entity = 'edge' AND op = 'update' AND (payload::jsonb #>> '{set,note}') IS NOT NULL)
)
INSERT INTO stamps (key, field, hlc, device_id)
SELECT DISTINCT ON (entity_id, field) entity_id, field, hlc, device_id
FROM candidates ORDER BY entity_id, field, hlc DESC, device_id DESC;

WITH candidates AS (
  SELECT entity_id,
         CASE entity WHEN 'persona' THEN 'content' WHEN 'conversation' THEN 'row'
           ELSE 'original:' || (payload::jsonb #>> '{field}') END COLLATE "C" AS field,
         hlc, device_id
  FROM changes WHERE op = 'set' AND entity IN ('persona', 'conversation', 'original')
)
INSERT INTO stamps (key, field, hlc, device_id)
SELECT DISTINCT ON (entity_id, field) entity_id, field, hlc, device_id
FROM candidates ORDER BY entity_id, field, hlc DESC, device_id DESC;

INSERT INTO stamps (key, field, hlc, device_id)
SELECT DISTINCT ON (entity_id) entity_id, 'create', hlc, device_id
FROM changes WHERE op = 'create' AND entity IN ('document', 'blob', 'edge')
ORDER BY entity_id, hlc, device_id;
