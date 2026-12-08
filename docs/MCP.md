# S247 MCP server guide

`s247 mcp` starts a newline-delimited JSON-RPC 2.0 Model Context Protocol server over `stdin` and `stdout` (`src/mcp/mod.rs`). It gives Claude Code and other MCP clients direct read access to your locally stored Site24x7 documentation knowledge base.

## 1. Protocol and transport guarantees

- **Transport:** `stdio`, one compact JSON-RPC 2.0 object per line on `stdout`, reading requests line by line from `stdin` until EOF.
- **Clean protocol stream:** All diagnostic logs (`tracing`) are routed to `stderr`; nothing non-RPC is ever written to `stdout`.
- **Handshake:** Supports `initialize` (echoes `2024-*`, `2025-*`, or `2026-*` client `protocolVersion`, defaulting to `"2024-11-05"`), `notifications/initialized` (silent notification, no response emitted), `ping`, `tools/list`, and `tools/call`.
- **Standard JSON-RPC error codes:** `-32700` parse error, `-32600` invalid `jsonrpc` field, `-32601` unknown method, `-32602` invalid params or unknown tool name. Tool execution failures return `{ "isError": true, "content": [{ "type": "text", "text": "<message>" }] }`.

## 2. Registration

Register globally for your user in Claude Code:

```bash
claude mcp add -s user s247 -- s247 mcp
```

Generic MCP JSON configuration (`.mcp.json` or host settings):

```json
{
  "mcpServers": {
    "s247": {
      "command": "s247",
      "args": ["mcp"]
    }
  }
}
```

Note on Claude Code folder trust: if `claude mcp list` reports `folder not trusted` in a project directory, run `claude` once inside that folder and confirm trust.

## 3. Exposed tools

### `s247_search`

Search locally indexed Site24x7 documentation chunks.

- **Retrieval behavior:** Runs semantic vector cosine search against `ollama.embedding_model` when embeddings exist and local Ollama is reachable; otherwise falls back automatically to SQLite FTS5 BM25 keyword search (`chunks_fts`) with zero local AI models running.
- **Arguments:**
  - `query` (string, required): search query text
  - `top_k` (integer, optional, `1..=50`, default `retrieval.top_k`): max chunks returned
- **Success payload (`content[0].text` JSON):**

```json
{
  "query": "Linux agent SSH",
  "retrieval_mode": "semantic",
  "model": "nomic-embed-text",
  "top_k": 5,
  "results": [
    {
      "rank": 1,
      "score": 0.75285,
      "document_id": 24,
      "chunk_id": 196,
      "stable_chunk_id": "8616dc308e3b09a1c1738bfc46566d57",
      "title": "Remote Installation of Linux Servers using SSH",
      "section_path": "Remote Installation of Linux Servers using SSH",
      "url": "https://www.site24x7.com/help/admin/adding-a-monitor/remote-installation-using-SSH.html",
      "content": "# Remote Installation of Linux Servers using SSH\n..."
    }
  ]
}
```

When Ollama is offline or unindexed, `retrieval_mode` is `"fts5"` and `model` is `"fts5"`.

### `s247_get_doc`

Fetch a full locally stored Site24x7 page and its chunk outline by `document_id`.

- **Arguments:**
  - `id` (integer, required, `>= 1`): numeric document ID (from `s247_search` or `s247 docs list`)
- **Success payload (`content[0].text` JSON):**
  - `id`, `title`, `canonical_url`, `status` (`ACTIVE` | `MISSING` | `DISALLOWED`), `status_reason`, `chunk_count`, `last_fetched_at`, `description`, `breadcrumbs`, `char_count`, `clean_text`, `http_status`, `chunks` (`[{ index, section_path, char_count, stable_chunk_id }]`).

### `s247_status`

Inspect database readiness, document and embedding counts, Ollama and Claude availability, and the active retrieval mode.

- **Arguments:** `{}` (none)
- **Success payload (`content[0].text` JSON):** Matches `s247 status --json` (`version`, `platform`, `config_file`, `data_dir`, `knowledge_base`, `components`, `setup_steps`, `ready`, `llm_backend`, `local_only`, `claude_available`, `retrieval_mode`).

## 4. Recommended workflow for MCP-using agents

1. Start with `s247_search` using concrete Site24x7 product keywords (`query`, optionally `top_k: 5..10`).
2. If results are empty or you suspect an unbuilt corpus, call `s247_status` to check `knowledge_base.documents.active` and `retrieval_mode`. If `knowledge_base` is `null` or empty, instruct the user to run `s247 update`.
3. When a chunk looks truncated or needs surrounding steps, call `s247_get_doc` with the hit's `document_id` to read `clean_text` and full context.
4. Always cite the exact `title` and `url` / `canonical_url` returned by S247 rather than inventing URLs.
