CREATE VIRTUAL TABLE chunks_fts USING fts5(
  title,
  section_path,
  content,
  tokenize = 'porter unicode61'
);

INSERT INTO chunks_fts(rowid, title, section_path, content)
SELECT c.id, d.title, c.section_path, c.content
FROM document_chunks c
JOIN documents d ON d.id = c.document_id;

CREATE TRIGGER chunks_ai_fts AFTER INSERT ON document_chunks BEGIN
  INSERT INTO chunks_fts(rowid, title, section_path, content)
  SELECT new.id, d.title, new.section_path, new.content
  FROM documents d
  WHERE d.id = new.document_id;
END;

CREATE TRIGGER chunks_au_fts AFTER UPDATE OF section_path, content ON document_chunks BEGIN
  DELETE FROM chunks_fts WHERE rowid = old.id;
  INSERT INTO chunks_fts(rowid, title, section_path, content)
  SELECT new.id, d.title, new.section_path, new.content
  FROM documents d
  WHERE d.id = new.document_id;
END;

CREATE TRIGGER chunks_ad_fts AFTER DELETE ON document_chunks BEGIN
  DELETE FROM chunks_fts WHERE rowid = old.id;
END;

CREATE TRIGGER documents_au_title_fts AFTER UPDATE OF title ON documents BEGIN
  DELETE FROM chunks_fts WHERE rowid IN (
    SELECT id FROM document_chunks WHERE document_id = new.id
  );
  INSERT INTO chunks_fts(rowid, title, section_path, content)
  SELECT c.id, new.title, c.section_path, c.content
  FROM document_chunks c
  WHERE c.document_id = new.id;
END;

CREATE TRIGGER documents_bd_fts BEFORE DELETE ON documents BEGIN
  DELETE FROM chunks_fts WHERE rowid IN (
    SELECT id FROM document_chunks WHERE document_id = old.id
  );
END;
