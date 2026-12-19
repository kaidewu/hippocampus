CREATE EXTENSION IF NOT EXISTS unaccent SCHEMA public;

CREATE FUNCTION h_unaccent(text) RETURNS text
  LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
  AS $$ SELECT public.unaccent('public.unaccent'::regdictionary, $1) $$;

CREATE AGGREGATE tsquery_or_agg(tsquery) (SFUNC = tsquery_or, STYPE = tsquery);

CREATE TABLE node_fts (node_id UUID PRIMARY KEY, tsv TSVECTOR NOT NULL);
CREATE INDEX node_fts_tsv ON node_fts USING GIN (tsv);
CREATE TABLE doc_fts (doc_id UUID PRIMARY KEY, tsv TSVECTOR NOT NULL);
CREATE INDEX doc_fts_tsv ON doc_fts USING GIN (tsv);

CREATE FUNCTION node_fts_vector(node_name text, aliases text, summary text) RETURNS tsvector
  LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT AS $$
  SELECT setweight(to_tsvector('simple', h_unaccent(node_name)), 'A') ||
         setweight(to_tsvector('simple', h_unaccent(aliases)), 'B') ||
         setweight(to_tsvector('simple', h_unaccent(summary)), 'C')
$$;

CREATE FUNCTION refresh_node_fts(target_id uuid) RETURNS void LANGUAGE sql AS $$
  DELETE FROM node_fts WHERE node_id = target_id;
  INSERT INTO node_fts (node_id, tsv)
  SELECT n.id, node_fts_vector(n.name,
         coalesce((SELECT string_agg(a.alias, ' ' ORDER BY a.alias_norm)
                   FROM node_aliases a WHERE a.node_id = n.id), ''),
         coalesce(n.summary, ''))
  FROM nodes n WHERE n.id = target_id AND n.deleted_at IS NULL;
$$;

CREATE FUNCTION sync_nodes_fts() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF TG_OP = 'DELETE' THEN
    DELETE FROM node_fts WHERE node_id = OLD.id;
  ELSIF TG_OP = 'INSERT' THEN
    INSERT INTO node_fts (node_id, tsv)
    VALUES (NEW.id, node_fts_vector(NEW.name, '', coalesce(NEW.summary, '')));
  ELSE
    IF OLD.id <> NEW.id THEN
      DELETE FROM node_fts WHERE node_id = OLD.id;
    END IF;
    PERFORM refresh_node_fts(NEW.id);
  END IF;
  RETURN NULL;
END;
$$;

CREATE FUNCTION sync_node_aliases_fts() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF TG_OP = 'DELETE' THEN
    PERFORM refresh_node_fts(OLD.node_id);
  ELSE
    PERFORM refresh_node_fts(NEW.node_id);
  END IF;
  RETURN NULL;
END;
$$;

CREATE FUNCTION sync_documents_fts() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF TG_OP <> 'INSERT' THEN
    DELETE FROM doc_fts WHERE doc_id = OLD.id;
  END IF;
  IF TG_OP <> 'DELETE' AND NEW.deleted_at IS NULL THEN
    INSERT INTO doc_fts (doc_id, tsv)
    VALUES (NEW.id, to_tsvector('simple', h_unaccent(NEW.text)));
  END IF;
  RETURN NULL;
END;
$$;

CREATE TRIGGER nodes_fts_ai AFTER INSERT ON nodes FOR EACH ROW
  WHEN (NEW.deleted_at IS NULL) EXECUTE FUNCTION sync_nodes_fts();
CREATE TRIGGER nodes_fts_au AFTER UPDATE OF name, summary, deleted_at ON nodes FOR EACH ROW
  EXECUTE FUNCTION sync_nodes_fts();
CREATE TRIGGER nodes_fts_ad AFTER DELETE ON nodes FOR EACH ROW EXECUTE FUNCTION sync_nodes_fts();

CREATE TRIGGER node_aliases_fts_ai AFTER INSERT ON node_aliases FOR EACH ROW
  EXECUTE FUNCTION sync_node_aliases_fts();
CREATE TRIGGER node_aliases_fts_au AFTER UPDATE ON node_aliases FOR EACH ROW
  EXECUTE FUNCTION sync_node_aliases_fts();
CREATE TRIGGER node_aliases_fts_ad AFTER DELETE ON node_aliases FOR EACH ROW
  EXECUTE FUNCTION sync_node_aliases_fts();

CREATE TRIGGER documents_fts_ai AFTER INSERT ON documents FOR EACH ROW
  WHEN (NEW.deleted_at IS NULL) EXECUTE FUNCTION sync_documents_fts();
CREATE TRIGGER documents_fts_au AFTER UPDATE OF text, deleted_at ON documents FOR EACH ROW
  EXECUTE FUNCTION sync_documents_fts();
CREATE TRIGGER documents_fts_ad AFTER DELETE ON documents FOR EACH ROW
  EXECUTE FUNCTION sync_documents_fts();

INSERT INTO node_fts (node_id, tsv)
SELECT n.id, node_fts_vector(n.name,
       coalesce((SELECT string_agg(a.alias, ' ' ORDER BY a.alias_norm)
                 FROM node_aliases a WHERE a.node_id = n.id), ''),
       coalesce(n.summary, ''))
FROM nodes n WHERE n.deleted_at IS NULL;
INSERT INTO doc_fts (doc_id, tsv)
SELECT id, to_tsvector('simple', h_unaccent(text)) FROM documents WHERE deleted_at IS NULL;
