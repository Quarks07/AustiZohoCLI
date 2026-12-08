CREATE TABLE crawl_runs (
  id INTEGER PRIMARY KEY,
  status TEXT NOT NULL CHECK (status IN ('RUNNING','COMPLETED','FAILED','ABORTED')),
  started_at TEXT NOT NULL,
  finished_at TEXT,
  seeds TEXT NOT NULL,
  dry_run INTEGER NOT NULL DEFAULT 0 CHECK (dry_run IN (0,1)),
  pages_visited INTEGER NOT NULL DEFAULT 0,
  pages_new INTEGER NOT NULL DEFAULT 0,
  pages_updated INTEGER NOT NULL DEFAULT 0,
  pages_unchanged INTEGER NOT NULL DEFAULT 0,
  pages_not_modified INTEGER NOT NULL DEFAULT 0,
  pages_missing INTEGER NOT NULL DEFAULT 0,
  pages_disallowed INTEGER NOT NULL DEFAULT 0,
  pages_failed INTEGER NOT NULL DEFAULT 0,
  error_summary TEXT
);

CREATE TABLE documents (
  id INTEGER PRIMARY KEY,
  canonical_url TEXT NOT NULL UNIQUE,
  title TEXT NOT NULL,
  description TEXT,
  breadcrumbs TEXT,
  clean_text TEXT NOT NULL,
  raw_sha256 TEXT NOT NULL,
  clean_sha256 TEXT NOT NULL,
  char_count INTEGER NOT NULL CHECK (char_count >= 0),
  chunk_count INTEGER NOT NULL DEFAULT 0 CHECK (chunk_count >= 0),
  http_status INTEGER NOT NULL,
  etag TEXT,
  last_modified TEXT,
  status TEXT NOT NULL CHECK (status IN ('ACTIVE','MISSING','DISALLOWED')),
  status_reason TEXT CHECK (status_reason IS NULL OR status_reason IN ('robots','noindex','http_404','http_410')),
  first_seen_at TEXT NOT NULL,
  last_fetched_at TEXT NOT NULL,
  last_changed_at TEXT NOT NULL,
  last_crawl_run_id INTEGER REFERENCES crawl_runs(id) ON DELETE SET NULL,
  last_seen_run_id INTEGER REFERENCES crawl_runs(id) ON DELETE SET NULL,
  CHECK ((status = 'ACTIVE') = (status_reason IS NULL))
);
CREATE INDEX idx_documents_status ON documents(status);

CREATE TABLE document_chunks (
  id INTEGER PRIMARY KEY,
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  chunk_index INTEGER NOT NULL,
  heading TEXT,
  section_path TEXT NOT NULL,
  content TEXT NOT NULL,
  char_count INTEGER NOT NULL CHECK (char_count > 0),
  token_estimate INTEGER NOT NULL CHECK (token_estimate > 0),
  chunk_hash TEXT NOT NULL,
  stable_chunk_id TEXT NOT NULL UNIQUE,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX idx_chunks_document ON document_chunks(document_id, chunk_index);

CREATE TABLE document_url_aliases (
  url TEXT PRIMARY KEY,
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('normalized','redirect','canonical')),
  created_at TEXT NOT NULL
);
CREATE INDEX idx_aliases_document ON document_url_aliases(document_id);

CREATE TABLE document_links (
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  target_url TEXT NOT NULL,
  PRIMARY KEY (document_id, target_url)
) WITHOUT ROWID;

CREATE TABLE chunk_embeddings (
  id INTEGER PRIMARY KEY,
  document_chunk_id INTEGER NOT NULL REFERENCES document_chunks(id) ON DELETE CASCADE,
  stable_chunk_id TEXT NOT NULL,
  model_name TEXT NOT NULL,
  model_digest TEXT,
  dimensions INTEGER NOT NULL CHECK (dimensions > 0),
  vector_format TEXT NOT NULL CHECK (vector_format = 'f32le'),
  vector_data BLOB NOT NULL CHECK (length(vector_data) = dimensions * 4),
  chunk_hash TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE (document_chunk_id, model_name)
);

CREATE VIEW active_documents AS
  SELECT * FROM documents WHERE status = 'ACTIVE';

CREATE VIEW active_document_chunks AS
  SELECT c.* FROM document_chunks c
  JOIN documents d ON d.id = c.document_id
  WHERE d.status = 'ACTIVE';
