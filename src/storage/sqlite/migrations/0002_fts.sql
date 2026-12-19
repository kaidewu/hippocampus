CREATE VIRTUAL TABLE node_fts USING fts5(
  name, aliases, summary, node_id UNINDEXED,
  tokenize = 'unicode61 remove_diacritics 2');
CREATE VIRTUAL TABLE doc_fts USING fts5(
  text, doc_id UNINDEXED,
  tokenize = 'unicode61 remove_diacritics 2');

CREATE TRIGGER nodes_fts_ai AFTER INSERT ON nodes WHEN new.deleted_at IS NULL BEGIN
  INSERT INTO node_fts (name, aliases, summary, node_id)
  VALUES (new.name, '', coalesce(new.summary, ''), new.id);
END;
CREATE TRIGGER nodes_fts_au AFTER UPDATE OF name, summary, deleted_at ON nodes BEGIN
  DELETE FROM node_fts WHERE node_id = old.id;
  INSERT INTO node_fts (name, aliases, summary, node_id)
  SELECT new.name,
         coalesce((SELECT group_concat(alias, ' ') FROM node_aliases WHERE node_id = new.id), ''),
         coalesce(new.summary, ''), new.id
  WHERE new.deleted_at IS NULL;
END;
CREATE TRIGGER node_aliases_fts_ai AFTER INSERT ON node_aliases BEGIN
  DELETE FROM node_fts WHERE node_id = new.node_id;
  INSERT INTO node_fts (name, aliases, summary, node_id)
  SELECT n.name,
         coalesce((SELECT group_concat(alias, ' ') FROM node_aliases WHERE node_id = n.id), ''),
         coalesce(n.summary, ''), n.id
  FROM nodes n WHERE n.id = new.node_id AND n.deleted_at IS NULL;
END;
CREATE TRIGGER documents_fts_ai AFTER INSERT ON documents WHEN new.deleted_at IS NULL BEGIN
  INSERT INTO doc_fts (text, doc_id) VALUES (new.text, new.id);
END;
CREATE TRIGGER documents_fts_au AFTER UPDATE OF text, deleted_at ON documents BEGIN
  DELETE FROM doc_fts WHERE doc_id = old.id;
  INSERT INTO doc_fts (text, doc_id) SELECT new.text, new.id WHERE new.deleted_at IS NULL;
END;

INSERT INTO node_fts (name, aliases, summary, node_id)
SELECT n.name,
       coalesce((SELECT group_concat(a.alias, ' ') FROM node_aliases a WHERE a.node_id = n.id), ''),
       coalesce(n.summary, ''), n.id
FROM nodes n WHERE n.deleted_at IS NULL;
INSERT INTO doc_fts (text, doc_id) SELECT text, id FROM documents WHERE deleted_at IS NULL;
