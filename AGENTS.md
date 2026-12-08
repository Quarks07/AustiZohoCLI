# Agent guide for S247

S247 (`s247`) is a local-first Rust 2024 CLI and MCP stdio server for Site24x7 product documentation (`src/main.rs` -> `s247::run` in [src/lib.rs](src/lib.rs)).

## Where to read first

Read only what your task touches:

| Task / area | Read before editing |
|---|---|
| Standing rules, dev environment, check commands | [PROJECT_CONTEXT.md](PROJECT_CONTEXT.md) |
| Module boundaries, traits, LLM routing, FTS5, security | [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| MCP stdio server (`s247 mcp`) and agent tool contracts | [docs/MCP.md](docs/MCP.md) |
| Engineering specification (Sections 12 and 13 win on conflicts) | [docs/SPEC.md](docs/SPEC.md) |
| Retrieval thresholds and evaluation setup | [docs/EVALUATION.md](docs/EVALUATION.md) |
| CLI usage, TOML config, env vars | [README.md](README.md) |

## Non-negotiable invariants

1. **Strict compiler and lint discipline:** Follow `Cargo.toml` and `clippy.toml`. Keep `unsafe_code` forbidden and keep `.unwrap()`, `.expect()`, `panic!`, `dbg!`, `todo!`, and `unimplemented!` out of non-test code.
2. **Stdout vs stderr separation:** Structured output (`--json`), streamed answers, interactive shell output, and `s247 mcp` JSON-RPC responses go to `stdout`. All `tracing` logs and human errors go to `stderr` so `s247 mcp` and `--json` streams never corrupt.
3. **Network and compliance boundaries:**
   - Crawler requests stay strictly within `https://www.site24x7.com/help/` (verified per redirect hop, robots.txt fail-closed).
   - Ollama client (`src/ollama.rs`) accepts loopback hosts only (`127.0.0.1`, `localhost`, `[::1]`) with system proxy disabled and redirects rejected.
   - `--local-only` / `S247_LOCAL_ONLY=true` / `llm.local_only = true` completely bypasses the `claude` CLI and forces local Ollama.
   - Grounded answers report the true generator (`InferenceBackend::ClaudeCli` vs `LocalOllama`) in both footers and JSON, and abstentions skip calling either model.
4. **SQLite migrations are append-only:** Never alter an applied migration (`migrations/0001_initial.sql`, `migrations/0002_fts5.sql`); `src/storage/migrations.rs` enforces SHA-256 checksums.
5. **Cross-platform portability:** Keep `rustls` (no OpenSSL), `rusqlite` `bundled`, `directories`, and case-unique filenames across the whole repo (`tests/portability.rs` enforces `no_two_paths_differ_only_by_case`).
6. **100% offline test suite:** Use `tiny_http` loopback fakes, `EnvSnapshot::from_pairs(...)` (never mutate process env), and `S247_CLAUDE_CMD` set to local stubs or `"__s247_test_disabled__"` so `cargo test` never hits the network or live Claude auth.

## Verification before finishing

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo build --release
```

Note: Do not duplicate codebase specs in `CLAUDE.md`; it loads `@AGENTS.md` directly.
