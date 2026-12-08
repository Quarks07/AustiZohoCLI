# S247 specification

This is the approved engineering spec for S247 (`s247`), a local-first AI documentation CLI for Site24x7 product docs. The user's product brief is [PRODUCT_BRIEF.md](PRODUCT_BRIEF.md); this spec is how we build it. Section 9 lists the changes the user approved on 2026-12-08, and section 12 the additions from the product brief. Where a later section differs from an earlier one, the later one wins.

The goal is a Mac deliverable: on an Apple Silicon Mac, every command works end to end, including `ask`, `explain`, and `chat` answered by local Ollama models.

## 1. Hard constraints

- Project name S247, binary `s247`, idiomatic stable Rust (edition 2024, toolchain pinned in `rust-toolchain.toml`).
- Development happens on Linux (quarks-nas). The final showcase runs on Apple Silicon macOS (`aarch64-apple-darwin`) with no code or config changes.
- Local AI only: Ollama on loopback by default in `--local-only` mode (see section 13 for `auto` Claude CLI fallback and MCP mode). No external inference when `--local-only` or `S247_LOCAL_ONLY=true` is active.
- Storage: embedded SQLite via `rusqlite` with `bundled`.
- Scope: Site24x7 product documentation only. Never perform monitoring operations, change accounts, or run admin actions.
- External HTTP only for approved documentation ingestion and Cargo downloads. Embeddings and LLM calls stay on loopback.
- Never pull Ollama models without asking the user.

## 2. CLI

```text
s247                                  # interactive documentation shell (default when omitted)
s247 [--local-only | --backend auto|claude|ollama] [--json] ...
s247 --help | --version
s247 status
s247 config show
s247 update --seed <url> [--seed-file <path>] [--dry-run] [--max-pages N] [--max-depth N] [--force] [--verbose]
s247 docs list [--limit N] [--status ACTIVE|MISSING] [--verbose]
s247 docs show <id>
s247 index [options]                 # explicit embedding generation and coverage report
s247 search "<query>" [--top-k N] [--threshold F]
s247 ask "<question>" [--top-k N]
s247 explain "<topic>"
s247 chat
s247 mcp                              # stdio JSON-RPC 2.0 MCP server (s247_search, s247_get_doc, s247_status)
```

Exit codes: 0 OK, 1 runtime or config error, 2 usage error (clap), 3 not implemented yet. Results go to stdout; logs and diagnostics go to stderr.

## 3. Architecture

Ingestion and indexing are offline steps. Asking a question never re-crawls or re-processes the corpus.

Ingestion: approved seed URLs -> URL normalization -> scope filter (exact host allowlist + path-segment prefix) -> robots.txt policy -> controlled fetcher (manual redirects, retries, rate limit, conditional ETag/Last-Modified) -> HTML extraction (no JS) -> SHA-256 clean-content comparison -> heading-aware chunking (stable chunk IDs, breadcrumbs) -> transactional SQLite writes -> explicit `index` step: Ollama `POST /api/embed` with `nomic-embed-text` -> float32 little-endian BLOBs.

Runtime: clap command -> service layer -> query embedding (`search_query: ` prefix) -> one joined SQL query for active, valid candidates -> exact cosine similarity in f64 -> top-k chunks with source metadata -> budget-aware, injection-hardened context -> local Ollama LLM -> grounded answer with sources, or an honest "not in the docs".

### Module layout

Single crate with a library (`src/lib.rs`) and a thin `src/main.rs`. See [ARCHITECTURE.md](ARCHITECTURE.md) for full call graphs and invariants.

- `cli.rs`, `app.rs`: clap definitions (`Option<Command>` defaulting to interactive shell) and service/MCP dispatch.
- `config/`: layered config (defaults < config file < `S247_*` env vars < CLI flags), `LlmConfig`, and platform paths.
- `storage/`: connection setup, checksummed migrations (`0001_initial.sql`, `0002_fts5.sql`), repositories.
- `crawler/`: URL normalizer, scope policy, robots.txt, fetcher, extractor, chunker, BFS crawl engine.
- `retrieval/`: `EmbeddingProvider` trait + Ollama provider, BLOB codec, embedding persistence, cosine engine, SQLite FTS5 (`fts.rs`), `HybridFallbackRetriever`.
- `llm/`: `LlmProvider` trait, isolated `claude -p` subprocess client (`claude.rs`), silent `auto` / `--local-only` router (`routing.rs`).
- `ollama/`: loopback-only HTTP/NDJSON Ollama embed and chat clients.
- `rag/`: context builder, nonce prompt isolation, citation/URL sanitizer, ask and explain execution.
- `mcp/`: stdio JSON-RPC 2.0 MCP server (`s247_search`, `s247_get_doc`, `s247_status`).
- `services/`: status, config report, ingestion orchestration, search, interactive shell/chat, document queries, advisory file locking.

### Code rules

- No `.unwrap()`, `.expect()`, `panic!`, `todo!`, or `unimplemented!` outside tests (clippy denies them). No `unsafe`.
- `thiserror` for domain errors; `anyhow` only at the CLI boundary if needed.
- Enums with typed payloads so invalid states can't be represented.
- Traits for `DocsFetcher`, `EmbeddingProvider`, `LlmProvider`, and repositories, so every test runs offline with deterministic stubs.
- Lean abstractions: no factories, no empty placeholder files.

## 4. Storage (SQLite)

Every connection sets `foreign_keys = ON`, `journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`.

Migrations are versioned, transactional, embedded with `include_str!`, and checked by SHA-256. A changed or duplicate migration is rejected.

Tables:

- `documents`: canonical URL, title, description, section metadata, clean text, raw and clean SHA-256, counts, HTTP status, ETag, Last-Modified, timestamps, `status` (`ACTIVE`, `MISSING`, `DISALLOWED`), `status_reason`, last crawl run FK, last seen run.
- `document_chunks`: document FK (`ON DELETE CASCADE`), chunk index, heading, section path, content, char count, token estimate, `chunk_hash`, `stable_chunk_id`, timestamps.
- `document_url_aliases`: normalized, redirect, and canonical URL mappings.
- `document_links`: outgoing in-scope links per document (see 9.8).
- `crawl_runs`: status (including `ABORTED`), timestamps, pages visited, counters, error summary.
- `schema_migrations`.
- `chunk_embeddings`: `document_chunk_id` FK (`ON DELETE CASCADE`), `stable_chunk_id`, `model_name`, `model_digest`, `dimensions > 0`, `vector_data` BLOB, `vector_format`, `chunk_hash`, timestamps. Unique on `(document_chunk_id, model_name)`.
- Views `active_documents` and `active_document_chunks` contain only `ACTIVE` documents.

## 5. Crawling, extraction, chunking

- URL rules: resolve relative URLs; lowercase scheme and host; drop fragments and default ports; drop tracking params but keep meaningful ones; reject embedded credentials and path traversal; exact host allowlist; path prefixes matched on segment boundaries; reject static assets and auth pages; enforce `max_pages` and `max_depth`. Never widen scope automatically.
- HTTP: manual redirects with every hop checked against scope and security rules, loop detection, hop cap. Bounded streamed bodies, Content-Type check, timeouts, exponential backoff with jitter, `Retry-After`, rate limiting.
- robots.txt: parse and cache; longest match wins between Allow and Disallow; honor `Crawl-delay`. A 404 or 410 robots.txt allows all. Network errors, 5xx, timeouts, or cross-origin redirects fail closed.
- Extraction: configurable main-content selectors with no blind `<body>` fallback. Honor `X-Robots-Tag` and meta `noindex`/`nofollow`. Keep headings, paragraphs, nested lists, tables, inline code, and code-block indentation. No JS. Deterministic SHA-256 of clean content.
- Chunking defaults: `target_chars=1500`, `max_chars=2000`, `min_chars=250`, `overlap_chars=200`, `respect_headings=true`. Keep breadcrumbs and code fences; repeat table headers when splitting large tables. `stable_chunk_id` derives from (document identity, section path, content hash, occurrence), so unchanged chunks keep their IDs and embeddings across re-crawls.
- Incremental: first a conditional request (`If-None-Match` / `If-Modified-Since` -> 304), then a clean-content hash comparison. 404/410 marks a document `MISSING`. 429, 5xx, and timeouts never do.

## 6. Embeddings and search

- `POST /api/embed` only (not `/api/embeddings`). Prefix `search_document: ` for chunks and `search_query: ` for queries, exactly once.
- Reject empty input, malformed JSON, empty vectors, NaN/Inf, batch count or dimension mismatches, and f32 overflow. Never hardcode 768. Never substitute a model. Never fabricate a vector.
- Store f32 little-endian BLOBs (4 bytes per dimension). Skip rows whose `(chunk_id, stable_chunk_id, chunk_hash, model_name)` already match. Batch in transactions with persisted, skipped, and failed counts.
- Search: one joined query enforcing `ACTIVE` status and matching `chunk_hash`, `stable_chunk_id`, `model_name`, and valid format and dimensions. Cosine in f64, stable for tiny and large magnitudes, safe on zero vectors. Sort by score descending, then `stable_chunk_id` ascending. `top_k` default 5, max 50, optional threshold.

## 7. LLM and RAG

- Local Ollama generation. The default model in config is `llama3.2`. The model is configurable and the code is model-agnostic.
- Prompts use only the retrieved chunks and cite title, section path, and canonical URL.
- Untrusted documentation text is isolated from system instructions so scraped text can't take over the assistant.
- If the docs don't cover the question, say so. Never invent URLs or Site24x7 features.
- `status` reports `OPERATIONAL`, `AVAILABLE`, `CONFIGURED`, `UNAVAILABLE`, or `NOT_IMPLEMENTED` honestly.

## 8. Security

1. Local inference only.
2. Every Ollama client (status probe, embeddings, chat) accepts only loopback URLs (`127.0.0.1`, `::1`, `localhost` resolved to loopback), with no proxies and no redirects.
3. Never log credentials or sensitive headers.
4. `cargo test` is fully offline and deterministic: loopback test servers and stub providers only. Never crawl real Site24x7 URLs in tests.
5. Commands not built yet exit 3 with a clear message.

## 9. Approved changes (2026-12-08)

1. Linux is the dev machine; GitHub Actions builds and tests on Apple Silicon macOS (section 10 has the trigger rules).
2. Portability: reqwest with default features off plus `rustls`; rusqlite `bundled`; `directories::ProjectDirs` for paths with `S247_DATA_DIR` and `S247_CONFIG_DIR` overrides; no two paths that differ only by letter case.
3. One crate with a library part and a thin `main.rs`.
4. Blocking HTTP (reqwest `blocking`), no async runtime in our code. Ollama streaming is read line by line (NDJSON).
5. The Ollama client calls `.no_proxy()`, uses `redirect::Policy::none()`, and connects only to 127.0.0.1 or ::1 (`localhost` is pinned to loopback). All Ollama calls go through this one client.
6. Every chat request sets `options.num_ctx`. Every embed request sets `truncate: false`. The embedded text (prefix + title + section path + chunk at `max_chars`) must fit inside `nomic-embed-text`'s context window even for token-dense code and URL chunks: budget at worst about 1 token per 2 chars, enforce a hard per-input token estimate cap before sending, and split further when over it.
7. Store the model digest (from `/api/show`) beside the model name; a new digest means re-embedding.
8. `document_links` remembers each page's in-scope links. When a parent returns 304, its known children are still queued for refresh.
9. Pages that become `noindex` or robots-disallowed get `DISALLOWED` with `status_reason` (`robots` or `noindex`). The rows stay; search and answers ignore them.
10. A page that still loads but is no longer linked stays `ACTIVE`; only `last_seen_run` changes. Only a confirmed 404 or 410 means `MISSING`.
11. `update` and `index` take an OS-level advisory lock on a lock file in the data dir (released by the OS when the process dies, so a crash or SIGKILL never leaves a stale lock). Runs left `RUNNING` are marked `ABORTED` at startup.
12. Crawl defaults: 500 pages, depth 6, 1 request per second, an honest User-Agent with no personal details. Scope is exactly `https://www.site24x7.com/help/`. Regional domains (`.eu`, `.in`, and others) are excluded.
13. Exit codes 0/1/2/3 as in section 2.
14. The embedded text is title + section path + chunk content. `chunk_hash` covers exactly that text.
15. The program prints the source list from the database. URLs never come from model output. Cited `[S1]`-style IDs are checked against the sources given. If no chunk passes the threshold, `ask` abstains without calling the LLM.
16. Each doc chunk is wrapped in tags with a per-request random nonce, and any copy of the tag inside the text is escaped.
17. Answers stream to the terminal.
18. Tests use `tiny_http` loopback servers, `proptest` (URL normalizer, robots parser, chunker, BLOB codec, cosine), `tempfile`, and the built binary. A separate, manual retrieval-quality check runs against real Ollama, outside `cargo test`.
19. Thinking models (for example `qwen3.5:4b`): the chat client disables thinking when the model supports it (`think: false`) and ignores any `thinking` fields in responses, so only the answer streams.

## 10. Environments

- quarks-nas (Ubuntu, x86_64, 7.1 GB RAM, no GPU): Rust builds, offline tests, Git, CI. No Ollama here. Cargo runs at most 4 jobs (`~/.cargo/config.toml`).
- StrangeQuarks07 (Windows 11, RTX 4060 8 GB): GPU Ollama on `127.0.0.1:11434` with `OLLAMA_MAX_LOADED_MODELS=2` and models `nomic-embed-text`, `qwen3.5:4b`, `llama3.2`. A reverse SSH tunnel exposes it to the NAS as `127.0.0.1:11434`, so S247 still sees a loopback Ollama.
- Apple Silicon Mac (showcase): native `s247` plus local Ollama on `127.0.0.1:11434`.
- CI: Linux job on every push. macOS (`macos-latest`) job only on `workflow_dispatch`, `v*` tags, and PRs into `main`. Both use `Swatinem/rust-cache`.

## 11. Milestones

| | Scope |
|---|---|
| M0 | Toolchain, Cargo project, lint policy, portability guard tests, GitHub repo, CI, Ollama on StrangeQuarks07 |
| M1 | CLI layout, layered config, logging, exit codes, `status`, `config show`, paths. Unbuilt commands exit 3 |
| M2 | Migrations, URL rules, robots, fetcher, extractor, chunker, incremental crawl, lock, `update`, `docs`, offline end-to-end tests |
| M3 | Embeddings, BLOB storage, `index`, cosine search, `search`, quality check |
| M4 | Prompt builder, citations, abstention, `ask` with streaming |
| M5 | `explain`, `chat`, final status |
| M6 | Hardening, benchmarks, `cargo audit`, release profile, install guide for Linux and macOS |

After every milestone these must pass with real output: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`, `cargo build --release`, and smoke runs of `./target/release/s247`.

## 12. Additions from the product brief (2026-12-08)

1. Main target: Apple Silicon Mac, with all commands working against the Mac's local Ollama. The StrangeQuarks07 GPU Ollama is only for temporary testing during development.
2. Structured output for external tools: a global `--json` flag. It makes `status`, `config show`, `docs list`, `docs show`, `search`, `index`, and `ask` print one JSON document to stdout instead of formatted text.
3. `ask` and `explain` terminal layout:

   ```text
   S247 — Documentation Assistant

   <answer text, with steps as a numbered list when the docs give steps>

   Sources:
   [1] <document title> — <section path>
       <canonical URL>
   [2] ...

   AI inference: Local Ollama (<model>)
   Response type: Documentation-grounded | Insufficient documentation
   ```

   The program builds the source lines from the database (9.15). When `ask` abstains, the response type is `Insufficient documentation` and the output lists the closest sections found, if any.
4. `explain "<feature>"` gives a longer, structured explanation (what it is, when to use it, how to configure it, related features) from the same retrieval. It follows the same grounding and citation rules as `ask`.
5. `search` works offline (no internet) whenever the local embedding model is available. It never calls the LLM.
6. Mac setup help: when Ollama or a model is missing, `status` names the problem and prints the exact fix (install Ollama, `ollama pull nomic-embed-text`, `ollama pull llama3.2`). `s247` never pulls a model by itself.
7. M6 evaluation covers retrieval accuracy (a fixed question set with expected source pages, reporting hit@k), answer groundedness, response latency, memory use, a security review, and the macOS build. Distribution is a single native binary plus an install guide.
8. Future extensions, not required now: hybrid keyword + semantic search, shell completion, documentation filters. Keep module boundaries clean enough to add them later.

## 13. Approved amendment: Claude auto-fallback, interactive default, and MCP mode (2026-12-09)

1. **Configurable LLM routing (`llm.backend = auto | claude | ollama`, default `auto`):**
   - In `auto` mode, `ask`, `explain`, and `chat` try the local `claude` CLI (`claude -p --tools= --no-session-persistence --output-format stream-json --system-prompt-file ...`) first with grounded SQLite chunks piped over stdin.
   - If `claude` is missing, unauthenticated, offline, times out, or errors before streaming output, `s247` falls back silently to local Ollama (`127.0.0.1:11434`), logging fallback details at `tracing::debug!` only.
   - `claude` runs with all built-in tools and MCP servers disabled so it can only use the `<doc-{nonce}>` excerpts passed from SQLite. All source citations, URL scrubbing, and abstention checks remain enforced locally.
2. **Strict local-only lock (`--local-only` / `S247_LOCAL_ONLY=true` / `llm.local_only = true`):**
   - Completely disables the Claude CLI backend and forces local Ollama only for strict local demos and offline runs.
   - Footers (`AI inference: Local Ollama (...)` vs `AI inference: Claude Code (...)`) and JSON (`"inference": "local_ollama"` vs `"claude_cli"`) always report the actual backend that generated the answer.
3. **Zero-Ollama SQLite FTS5 fallback:**
   - Migration `0002_fts5.sql` maintains a `chunks_fts` FTS5 table (`porter unicode61`) synchronized via SQLite triggers on `documents` and `document_chunks`.
   - `s247 search` and `s247 mcp` (`s247_search`) use semantic vector search when local Ollama embeddings are available and seamlessly fall back to FTS5 keyword/BM25 search when Ollama is offline.
4. **Interactive default shell and MCP server:**
   - Running bare `s247` with no subcommand opens the interactive terminal session (supporting `/help`, `/status`, `/update`, `/index`, `/search`, `/docs`, `/config`, `/explain`, `/exit`, and plain questions) instead of printing help and exiting; `s247 --help` prints CLI usage.
   - `s247 mcp` runs a newline-delimited JSON-RPC 2.0 MCP stdio server on stdin/stdout (logs strictly on stderr) exposing `s247_search`, `s247_get_doc`, and `s247_status`.
5. **Offline test isolation:** `cargo test` mocks both Ollama (`tiny_http` loopback) and the `claude` CLI (`S247_CLAUDE_CMD` pointing to a local test script or disabled sentinel) and never requires live Claude auth or a running Ollama server.
