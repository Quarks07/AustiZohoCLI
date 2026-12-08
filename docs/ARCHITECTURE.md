# S247 architecture

S247 is a single Rust binary crate with a library core (`src/lib.rs`) and a thin binary wrapper (`src/main.rs`). Ingestion, indexing, search, grounded generation, and MCP serving share one config, storage, and retrieval core while separating external I/O behind traits.

## 1. Execution lifecycle and output contract

1. `main.rs` captures OS args and `EnvSnapshot::capture()` and calls `s247::run(args, &env)`.
2. `Cli::try_parse_from` (`src/cli.rs`) parses global flags before or after any subcommand (`--json`, `--local-only`, `--backend`, `-v`/`-q`, `--config`, `--data-dir`, `--ollama-url`).
   - If `cli.command` is `None`, `app::dispatch` enters the interactive terminal session (`services::chat::run` with `allow_unready_db = true`).
   - Usage errors return exit code `2` via clap; application/runtime errors return `AppError::exit_code()` (`1`, or `3` for `NotImplemented`).
3. `logging::init` configures `tracing_subscriber` strictly on `io::stderr`.
4. `app::dispatch` (`src/app.rs`) loads layered configuration (`config::load`) and routes to a service handler or `mcp::run`.

## 2. Configuration layering (`src/config/`)

Configuration merges four layers from lowest to highest precedence, preserving provenance per key (`Source::Default`, `File`, `Env(&'static str)`, `Flag(&'static str)`) for `s247 config show`:

1. Built-in defaults in `src/config/mod.rs`
2. Optional `config.toml` (or required when `--config <FILE>` is passed; unknown fields fail via `#[serde(deny_unknown_fields)]`)
3. `S247_*` environment variables (empty values count as unset)
4. CLI global flags (`--data-dir`, `--ollama-url`, `--backend`, `--local-only`)

Key invariants:
- `Config::effective_llm_backend()` returns `LlmBackend::Ollama` whenever `llm.local_only` is `true`, overriding `llm.backend`.
- `OllamaEndpoint::parse` (`src/ollama.rs`) accepts only `http` or `https` on `127.0.0.1`, `localhost`, or `[::1]` with root path and no credentials, query, or fragment.
- `ConfigReport` validates platform paths (`config::paths`) with `S247_CONFIG_DIR` / `S247_DATA_DIR` overrides.

## 3. Storage and migrations (`src/storage/`, `migrations/`)

`storage::open` and `storage::open_in_memory` set `foreign_keys = ON`, `journal_mode = WAL`, `synchronous = NORMAL`, and `busy_timeout = 5000`, then execute checksummed migrations (`src/storage/migrations.rs`).

| Migration | Objects created | Purpose |
|---|---|---|
| `0001_initial.sql` | `documents`, `document_chunks`, `document_url_aliases`, `document_links`, `crawl_runs`, `schema_migrations`, `chunk_embeddings`, views `active_documents` / `active_document_chunks` | Document store, incremental state, and `f32` little-endian vector storage |
| `0002_fts5.sql` | Virtual table `chunks_fts(title, section_path, content)` using `porter unicode61` + triggers (`chunks_ai_fts`, `chunks_au_fts`, `chunks_ad_fts`, `documents_au_title_fts`, `documents_bd_fts`) | Offline keyword/BM25 search synchronized on every insert, update, or delete |

Advisory OS file locks (`src/services/lock.rs`) guard concurrent `update` and `index` runs without leaving stale lock files after process crashes.

## 4. Crawl and chunking (`src/crawler/`)

- **Scope gate (`url.rs`):** Enforces exact host (`www.site24x7.com`) and path-segment prefix (`/help/`), strips fragments and tracking parameters, blocks credential URLs and traversal.
- **Robots and HTTP (`robots.rs`, `fetch.rs`):** Caches `robots.txt` rules (longest match wins; 404/410 allows; network/5xx/redirect fails closed). HTTP fetches check every manual redirect hop against scope, honor `Crawl-delay`, enforce body limits, and send `If-None-Match` / `If-Modified-Since`.
- **Extraction and chunking (`extract.rs`, `chunk.rs`):** Extracts targeted documentation containers without blind `<body>` fallback, checks `noindex`/`nofollow`, preserves lists/tables/code fences, and derives deterministic `stable_chunk_id` + `chunk_hash` values so unchanged chunks retain existing embeddings across refreshes.

## 5. Dual retrieval: semantic vectors + FTS5 fallback (`src/retrieval/`)

```text
query ─▶ HybridFallbackRetriever / retrieve_with_fallback
           ├── has_embeddings && Ollama reachable ─▶ POST /api/embed ("search_query: " + query)
           │                                         ─▶ cosine f64 ranking ─▶ RetrievalMode::Semantic
           └── EmbedError::Ollama (or no Ollama)  ─▶ fts::search_fts on chunks_fts (BM25 weights 3/2/1)
                                                     ─▶ RetrievalMode::Fts5
```

Important differences between callers:
- **Search and MCP (`services::search`, `mcp::call_search`):** Sets `allow_single_term_or = true`. When Ollama embeddings are absent or unreachable, falls back directly to SQLite FTS5 (`s247 search` still returns `NotReady` if `cov.current == 0` while Ollama IS reachable with the embedding model installed, reminding the user to run `s247 index`).
- **RAG answers (`services::answer::ContextRetriever`):** Enables FTS5 fallback (`can_fts_fallback`) only when Claude CLI is available and neither `--local-only` nor `llm.backend = ollama` is active, and passes `allow_single_term_or = false` (multi-term `OR` fallback requires `terms.len() >= 3` and at least 2 matched terms) so off-topic questions still abstain cleanly.
- **Abstention threshold (`rag::answer::answer_with`):** Filters `RetrievalMode::Semantic` hits against `retrieval.min_score` (`0.70` default); accepts `RetrievalMode::Fts5` hits directly since BM25 `(0, 0.999)` scales differently from cosine similarity.

## 6. LLM routing, Claude CLI, and grounding (`src/llm/`, `src/rag/`)

### Provider routing (`src/llm/routing.rs`)

`RoutedLlmProvider` inspects `local_only` and `backend`:
- `local_only == true` or `Ollama`: probes Ollama `/api/tags`, checks `chat_model`, streams via `OllamaClient::chat_stream` (`think: false` when supported).
- `Claude`: runs `ClaudeCliClient::generate_stream` only.
- `Auto`: tries `ClaudeCliClient` when found. If Claude CLI fails or exits with an error *before* emitting any non-empty delta, logs at `tracing::debug!` and falls back silently to local Ollama. Failures *after* partial output fail closed (`LlmError::Claude`) instead of splicing two models mid-answer.

### Claude CLI execution (`src/llm/claude.rs`)

`ClaudeCliClient` runs Claude Code in isolated print mode so it acts strictly as a text generator over SQLite chunks:
- Resolves `claude` via `PATH` (checking `.exe`, `.cmd`, `.bat`, `.com` on Windows so npm `claude.cmd` wrappers work cleanly without executing extensionless POSIX shims).
- Writes the system prompt to a `tempfile::NamedTempFile` and passes `--system-prompt-file <path>`, piping the user question and XML-wrapped chunks over `stdin` (avoids OS command-line quoting limits).
- Passes `--tools= --no-session-persistence --disable-slash-commands --strict-mcp-config --output-format stream-json --verbose --include-partial-messages` so no files, web tools, or MCP servers are reachable during inference.
- Streams `text_delta` events and deduplicates trailing `assistant` / `result` payloads when deltas already streamed.
- Enforces `claude_timeout_secs` (using `taskkill /F /T /PID` on Windows) and output size bounds (64 KiB stderr, 16 MiB stdout).

### Prompt safety and citation sanitizing (`src/rag/`)

- `prompt::build_messages` wraps each chunk in `<doc-{nonce}>...</doc-{nonce}>` with a per-request random nonce and escapes any matching tag occurrences inside retrieved content.
- If retrieval yields no qualifying chunks, `abstain_without_llm` emits `Insufficient documentation` and closest doc sections without calling Claude or Ollama.
- `citations::AnswerSanitizer` removes hallucinated `[n]` citations outside the retrieved set and replaces unauthorized URLs with `(link removed)` before rendering `Sources:` solely from SQLite rows.

## 7. Interactive shell vs `s247 chat` (`src/services/chat.rs`)

Both `s247` (no subcommand) and `s247 chat` share `services::chat`:
- Bare `s247` and interactive `s247 chat` enter `run_shell` (`allow_unready_db = true`), allowing `/status`, `/update [N]`, `/index`, `/search <query>`, `/docs [show <id>]`, `/config`, `/explain <topic>`, `/help`, `/exit`, `/quit`, and plain questions even before a database exists.
- Piped/non-TTY `s247 chat` preserves strict M5 behavior (`run_with_backends`, stateless plain turns or NDJSON `--json`, returning `NotReady` when no database exists).

## 8. Offline testing design (`tests/`)

Every unit and integration test runs without internet, live Ollama, or live Claude credentials:
- **Fake Ollama:** `tests/common/mod.rs` starts loopback `tiny_http` servers returning deterministic JSON/NDJSON fixtures.
- **Fake / disabled Claude CLI:** `tests/common/mod.rs` sets `S247_CLAUDE_CMD` to `"__s247_test_disabled__"` by default in Ollama integration tests; `tests/claude_and_mcp_cli.rs` spawns temporary `.cmd` (Windows) or `.sh` (POSIX) stub scripts emitting `stream-json` lines and asserting argv/stdin contracts.
- **Property tests and portability:** `proptest` verifies URL normalization, robots parsing, chunking invariants, BLOB encoding, and cosine stability; `tests/portability.rs` verifies `Cargo.lock` contains no `openssl`/`native-tls` and no repository paths collide on case-insensitive filesystems.
