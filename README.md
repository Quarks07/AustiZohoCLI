<img src="assets/icon.svg" width="64" height="64" alt="">

# S247

`s247` is a local-first Rust command-line tool and MCP server that answers questions from the official Site24x7 help documentation.

It crawls approved `https://www.site24x7.com/help/` pages, stores normalized chunks in SQLite with automatic FTS5 full-text indexing, generates local vector embeddings via Ollama, and routes grounded question-answering between your local `claude` CLI and a local Ollama server, with `--local-only` to enforce strict on-device inference.

## Key capabilities

- **Controlled local knowledge base:** Crawls only `https://www.site24x7.com/help/` (respecting `robots.txt`, rate limits, ETag/Last-Modified, and SHA-256 deduplication) into SQLite.
- **Dual search (semantic + zero-Ollama FTS5 fallback):** Searches cosine similarity over local `nomic-embed-text` embeddings and falls back transparently to SQLite FTS5 BM25 keyword search (`chunks_fts`) whenever Ollama is offline or unindexed.
- **Auto LLM routing + `--local-only` compliance lock:** In `auto` mode, sends grounded prompt excerpts to the local `claude` CLI (`claude -p --tools= --no-session-persistence ...`) and falls back silently to local Ollama (`llama3.2`) if Claude CLI is absent, unauthenticated, offline, or times out before output starts. Pass `--local-only` (or set `S247_LOCAL_ONLY=true`) to keep 100% of inference on local Ollama.
- **Interactive terminal shell by default:** Running `s247` with no arguments opens an interactive session (`/status`, `/update`, `/index`, `/search`, `/docs`, `/config`, `/explain`, `/help`, `/exit`), even before a database exists.
- **Native Claude Code MCP server (`s247 mcp`):** Exposes `s247_search`, `s247_get_doc`, and `s247_status` over stdio JSON-RPC 2.0.
- **Prompt injection defense & verified citations:** Wraps excerpts in per-request nonce XML tags, verifies every citation against retrieved chunks, strips unapproved URLs, and skips both models on off-topic abstentions.

## Install and build

Requires stable Rust (toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml)). No OpenSSL system dependency is needed (`rustls` + bundled SQLite). Linux needs `build-essential`; macOS needs Xcode Command Line Tools (see [docs/INSTALL-macOS.md](docs/INSTALL-macOS.md)).

Install `s247` onto your Cargo `PATH`:

```bash
cargo install --path . --locked
s247 --version
```

Or build from source without installing:

```bash
cargo build --release
```

Run `s247` from a terminal (`cmd`, PowerShell, or Unix shell).

## Typical first run

```bash
ollama pull nomic-embed-text
ollama pull llama3.2
s247 status
s247 update
s247 index
s247
```

Once docs are stored, you can run one-shot questions with either default routing or strict local Ollama:

```bash
s247 ask "How do I add a website monitor?"
s247 --local-only ask "How do I add a website monitor?"
```

## CLI commands and interactive shell

Run bare `s247` to enter the interactive session, or invoke a subcommand directly:

- `s247` (interactive default): Starts the REPL (`/help`, `/status`, `/update [N]`, `/index`, `/search <query>`, `/docs [show <id>]`, `/config`, `/explain <topic>`, `/exit`).
- `s247 status`: Reports configuration, SQLite knowledge base, embedding coverage, Ollama server/models, Claude CLI availability, and active retrieval mode.
- `s247 config show`: Displays effective values for every setting and which layer supplied each value.
- `s247 update`: Crawls and updates local Site24x7 documentation (supports `--max-pages`, `--max-depth`, `--seed`, `--seed-file`, `--dry-run`, `--force`).
- `s247 docs list` / `s247 docs show <id>`: Inspects stored documentation pages and chunk metadata.
- `s247 index`: Generates embeddings for unindexed or changed chunks (`--dry-run`, `--batch-size`, `--force`).
- `s247 search "<query>"`: Searches indexed docs semantically, or falls back to SQLite FTS5 when Ollama is unavailable (`--top-k`, `--threshold`).
- `s247 ask "<question>"`: Streams a grounded answer with verified source links and footer showing `Claude Code` or `Local Ollama` (`--top-k`).
- `s247 explain "<topic>"`: Generates a structured feature overview using the same grounding pipeline.
- `s247 chat`: Interactive chat session (supports piped/NDJSON turn mode when stdin is not a TTY).
- `s247 mcp`: Starts the newline-delimited MCP JSON-RPC 2.0 stdio server (`s247_search`, `s247_get_doc`, `s247_status`).

Global flags work before or after any subcommand: `--json`, `--local-only`, `--backend <auto|claude|ollama>`, `-v`/`--verbose`, `-q`/`--quiet`, `--config <FILE>`, `--data-dir <DIR>`, `--ollama-url <URL>`.

## Claude Code MCP integration

Register `s247` once in Claude Code so any session can search and inspect your local Site24x7 docs directly (even when Ollama is stopped):

```bash
claude mcp add -s user s247 -- s247 mcp
```

Full tool schemas, response payloads, and agent usage instructions are in [docs/MCP.md](docs/MCP.md).

## Configuration

`s247` layers `defaults < config.toml < S247_* env vars < CLI flags`. Pass `--config <FILE>` to require a specific TOML file.

Default config file locations:

- macOS: `~/Library/Application Support/s247/config.toml`
- Linux: `$XDG_CONFIG_HOME/s247/config.toml` (defaults to `~/.config/s247/config.toml`)
- Windows: `%APPDATA%\s247\config\config.toml`

Example `config.toml` showing all supported keys:

```toml
[llm]
backend = "auto" # "auto" | "claude" | "ollama"
local_only = false
claude_command = "claude"
claude_model = ""
claude_timeout_secs = 60

[ollama]
base_url = "http://127.0.0.1:11434"
embedding_model = "nomic-embed-text"
chat_model = "llama3.2"
probe_timeout_secs = 3
request_timeout_secs = 300

[paths]
data_dir = ""

[crawl]
seed_urls = ["https://www.site24x7.com/help/"]
allowed_host = "www.site24x7.com"
allowed_path_prefix = "/help/"
max_pages = 500
max_depth = 6
request_delay_ms = 1000
user_agent = "s247/0.1.0 (local documentation indexer)"

[chunking]
target_chars = 1500
max_chars = 2000
min_chars = 250
overlap_chars = 200
respect_headings = true

[retrieval]
top_k = 5
min_score = 0.70
```

Environment variables (empty values count as unset):

- `S247_CONFIG_DIR`: Override the directory containing `config.toml`.
- `S247_DATA_DIR`: Override the data directory where `s247.db` lives (`paths.data_dir`).
- `S247_OLLAMA_URL`: Override the loopback Ollama base URL (`ollama.base_url`).
- `S247_EMBEDDING_MODEL`: Override the embedding model (`ollama.embedding_model`).
- `S247_CHAT_MODEL`: Override the chat model (`ollama.chat_model`).
- `S247_LLM_BACKEND`: Override `llm.backend` (`auto`, `claude`, or `ollama`).
- `S247_LOCAL_ONLY`: Set `true` to disable Claude CLI and enforce local Ollama only (`llm.local_only`).
- `S247_CLAUDE_CMD`: Override the `claude` CLI executable path (`llm.claude_command`).
- `S247_CLAUDE_MODEL`: Override the Claude model passed to `claude -p` (`llm.claude_model`).
- `S247_LOG`: Override log filtering using `EnvFilter` syntax (for example `s247=debug`).

## Documentation index

- [AGENTS.md](AGENTS.md): Instructions, invariants, and context pointers for coding agents (`CLAUDE.md` loads `@AGENTS.md`).
- [PROJECT_CONTEXT.md](PROJECT_CONTEXT.md): Standing rules, dev environments, and verification checklist.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): Module boundaries, SQLite + FTS5 design, LLM routing, prompt security, and offline test harness.
- [docs/MCP.md](docs/MCP.md): JSON-RPC 2.0 protocol, tool schemas, and Claude Code workflow.
- [docs/SPEC.md](docs/SPEC.md): Full engineering specification.
- [docs/EVALUATION.md](docs/EVALUATION.md): Retrieval quality benchmarks, security audit summary, and binary size metrics.
- [docs/INSTALL-macOS.md](docs/INSTALL-macOS.md): Step-by-step Apple Silicon build and setup guide.
