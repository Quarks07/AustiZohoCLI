# Project context

## Purpose and main flow

`s247` is a single native Rust binary that runs as a Site24x7 CLI (`table`, `json`, `csv`) and a local stdio MCP server (`s247 mcp`) over the same typed core (`src/api/` and `src/auth/`). Offline `--mock` fixtures and live API v2.0 responses flow through the same parsers, math, filtering, sorting, and formatting paths.

## Authoritative documents and source

| Concern | Owner |
|---|---|
| Agent guide and optimization map | [AGENTS.md](AGENTS.md) |
| CLI entry, allocator init, tracing | [src/main.rs](src/main.rs) |
| Synchronous zero-Tokio CLI fast path | [src/cache/mod.rs](src/cache/mod.rs), [src/cli/mod.rs](src/cli/mod.rs) |
| Compile-time 884-operation catalog | [build.rs](build.rs), [src/catalog/mod.rs](src/catalog/mod.rs) |
| HTTP client, envelope parser, metadata cache | [src/api/client.rs](src/api/client.rs) |
| Raw API models and `RawMonitorConfig` deserializer | [src/api/models.rs](src/api/models.rs) |
| Service caches, memoization, dashboard/group rollups | [src/api/endpoints.rs](src/api/endpoints.rs), [src/api/rca.rs](src/api/rca.rs) |
| Filtering, search scoring, sorting, top-k selection | [src/api/query.rs](src/api/query.rs) |
| MCP stdio server and cached tool/prompt lists | [src/mcp/server.rs](src/mcp/server.rs) |
| Unix socket daemon (gated cleanly on non-Unix) | [src/daemon/mod.rs](src/daemon/mod.rs) |
| Benchmarks and verification harness | [BENCHMARK_REPORT.md](BENCHMARK_REPORT.md), [scripts/output_contract.py](scripts/output_contract.py) |

## Standing rules from the user

| Rule (in the user's words) | Applies to | Date | How to tell it is followed |
|---|---|---|---|
| Everything works the same as now, no output changes | All CLI commands, `--mock`, catalog ops, errors, and MCP responses | 2026-12-16 | `scripts/output_contract.py compare` passes all cases byte-for-byte against baseline goldens |
| Lowest memory usage and highest performance possible | Binary size, peak RSS, latency, allocations, caching | 2026-12-16 | `scripts/output_contract.py bench` and scale fixtures improve or stay flat without regressions |
| Document all performance improvements clearly so another agent can see them | Repository docs and agent guides | 2026-12-17 | `AGENTS.md`, `CLAUDE.md`, `README.md`, and `BENCHMARK_REPORT.md` list every optimization, file path, and invariant |

## Implementation choices and open decisions

- `[profile.release]` keeps `opt-level = "s"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, and `strip = true` to prioritize lowest binary size and RSS over minor `opt-level = 3` speed differences.
- The `axum` OAuth loopback callback server in [src/auth/oauth.rs](src/auth/oauth.rs) stays intact because edge-case request/header/shutdown behavior must match upstream exactly.
- `bench-fixtures` Cargo feature in [Cargo.toml](Cargo.toml) is off by default and used only for offline scale benchmarking via `S247_BENCH_FIXTURE_DIR`.
- `s247 daemon` Unix-domain-socket support in [src/daemon/mod.rs](src/daemon/mod.rs) is gated with `#[cfg(unix)]` so Windows builds and tests succeed without dropping standalone CLI functionality.

## Verification checklist

1. `cargo fmt --all -- --check`
2. `cargo clippy --all-targets --all-features -- -D warnings`
3. `cargo test` and `cargo test --all-features`
4. `cargo build --release` (or `./scripts/build_pgo.sh` when `llvm-tools` is installed)
5. `python3 scripts/output_contract.py capture <baseline-bin> <golden-dir>` and `python3 scripts/output_contract.py compare <new-bin> <golden-dir>`
