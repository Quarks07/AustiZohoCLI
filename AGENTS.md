# Agent instructions

Read [PROJECT_CONTEXT.md](PROJECT_CONTEXT.md) before modifying code. It holds standing rules for output parity, memory footprint, and verification.

Use `completion-loop` for any code or config change: build in the existing style, verify every requirement against real commands and tests, and update [PROJECT_CONTEXT.md](PROJECT_CONTEXT.md) if a standing user rule changes.

## Performance and memory optimizations implemented

Future agents modifying `s247` should preserve these optimizations and their parity invariants. Measured results live in [BENCHMARK_REPORT.md](BENCHMARK_REPORT.md).

### 1. Binary footprint, allocator, and startup

- **Release profile and Linux RELR relocations** ([Cargo.toml](Cargo.toml), [.cargo/config.toml](.cargo/config.toml)): `[profile.release]` sets `opt-level = "s"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, and `strip = true`. On `linux-gnu`, `.cargo/config.toml` passes `-Wl,-z,pack-relative-relocs`.
- **Portable 3-step PGO script** ([scripts/build_pgo.sh](scripts/build_pgo.sh)): Resolves `ROOT` relative to the script, avoids global `cargo install` unless `--install` is passed, keeps builds portable unless `S247_TARGET_CPU` is set, and falls back to plain release builds if `llvm-tools` is absent.
- **Minimal TLS and trimmed crate defaults** ([Cargo.toml](Cargo.toml), [src/api/client.rs](src/api/client.rs)): `reqwest` uses `rustls-no-provider` + `rustls` `ring` (dropping `aws-lc-rs`/`aws-lc-sys`). `rmcp`, `tracing`, and `mimalloc` use `default-features = false` with only needed features.
- **Low-footprint `mimalloc` tuning** ([Cargo.toml](Cargo.toml), [src/main.rs](src/main.rs)): Enables `mimalloc` `no_thp`. `configure_allocator()` runs first in `main()` before threads spawn and calls `mi_option_set` to disable eager arena commit (`4 -> 0`), purge immediately (`15 -> 0`), cap arena reserve to 16 MiB (`23 -> 16 * 1024`), and disable transparent huge pages (`43 -> 0`).
  - *Invariant:* Option integers `4`, `15`, `23`, `43` match `enum mi_option_e` in `mimalloc` v3 (`libmimalloc-sys` 0.1.49). Re-verify those indices if upgrading `mimalloc` or `libmimalloc-sys`.
- **Lazy tracing `EnvFilter`** ([src/main.rs](src/main.rs)): `init_tracing()` installs a static `LevelFilter` when `RUST_LOG` is unset, avoiding `EnvFilter` directive parsing on every CLI invocation while preserving identical `EnvFilter` behavior when `RUST_LOG` is set.
- **Skip exit teardown on one-shot CLI commands** ([src/cli/mod.rs](src/cli/mod.rs)): One-shot CLI dispatch wraps `Site24x7Service` in `ManuallyDrop` so exiting does not walk and purge thousands of heap objects right before the OS reclaims process memory.
  - *Invariant:* Never wrap long-lived commands (`Auth`, `Mcp`, `Daemon`) in `ManuallyDrop`.

### 2. Compile-time API catalog

- **Build-time catalog codegen** ([build.rs](build.rs), [src/catalog/mod.rs](src/catalog/mod.rs)): `build.rs` decompresses and validates `assets/api_catalog.json.gz` once at compile time and writes `$OUT_DIR/catalog_data.rs` as `&'static` `ApiCatalog`, `CatalogDomains`, and `[CatalogOperation]` slices of `&'static str`, `&'static [CatalogParam]`, and `&'static [&'static str]`. Zero runtime gzip decoding or JSON parsing occurs for any `ops` or catalog lookup.
- **Sorted static domain map** ([src/catalog/mod.rs](src/catalog/mod.rs)): `CatalogDomains` wraps a sorted `&'static [(&'static str, usize)]` slice with `binary_search_by_key` and custom `Serialize` via `collect_map`, preserving exact `BTreeMap` JSON key ordering.
- **Zero-copy catalog CLI tables** ([src/cli/ops_format.rs](src/cli/ops_format.rs), [src/cli/handlers.rs](src/cli/handlers.rs), [src/cache/mod.rs](src/cache/mod.rs)): `OpsSummaryRowRef`, `build_ops_domain_rows()`, and `print_ops_list_from_catalog()` borrow static strings directly instead of cloning `CatalogOperation` fields per row.

### 3. Single-pass parsing and lower-heap JSON models

- **One-pass API envelope unwrap** ([src/api/client.rs](src/api/client.rs)): `parse_envelope()` uses `TypedApiEnvelope<T>` to decode `data` directly in one pass when `code == 0` and `data` is non-null. Every other case (API errors, `null`/missing `data`, duplicate fields, invalid JSON) falls back to `parse_envelope_two_pass()` (`RawApiEnvelope` + `RawValue`) so error text and edge semantics stay byte-identical.
- **Direct `RawMonitorConfig` deserializer** ([src/api/models.rs](src/api/models.rs)): Hand-written `RawMonitorConfigVisitor` avoids serde derive's `#[serde(flatten)]` `Content` buffering across thousands of monitors, while matching derive behavior (map-only, aliases, duplicate-field errors, lenient helpers, insertion-ordered `extra`). Differential unit tests in `raw_monitor_config_tests` check parity against `RawMonitorConfigDerived`.
- **Discard unread status extras** ([src/api/models.rs](src/api/models.rs)): `RawCurrentStatusMonitor.extra` uses `IgnoredFields` instead of storing an unused `serde_json::Map<String, Value>` per monitor while still rejecting non-map JSON inputs.

### 4. Shared caches, memoization, and linear-time fleet indexing

- **Arc-shared TTL caches and metadata** ([src/api/client.rs](src/api/client.rs), [src/api/endpoints.rs](src/api/endpoints.rs)): `ServiceTtlCache` (`current_status`, `current_status_slim`, `monitor_groups`) and `get_monitors_metadata_shared()` store and return `Arc<...>` instead of cloning large payloads. `DiskMonitorsCacheRef` serializes `&[RawMonitorConfig]` to disk without cloning.
- **Weak-keyed fleet memoization** ([src/api/endpoints.rs](src/api/endpoints.rs)): `MonitorsMemo` caches the enriched `Arc<Vec<MonitorRecord>>` keyed by `Weak` pointers to input `Arc`s (avoiding pointer-reuse bugs without keeping expired payloads alive) and validates prefetched `/monitor_groups` without double-fetching. `FlattenMemo` caches `flatten_current_status` per payload while `push_or_merge_monitor` borrows `&RawCurrentStatusMonitor` before cloning.
- **Single-pass indexing and borrowed RCA slices** ([src/api/endpoints.rs](src/api/endpoints.rs), [src/api/rca.rs](src/api/rca.rs)): `build_monitor_groups_from_flat()` builds a single-pass `members_by_group` index instead of scanning the fleet per group. `list_events()` indexes `(monitor_id -> severities)` on demand instead of rescanning events per monitor. `rca.rs` operates on borrowed `&[MonitorRecord]` slices (`std::slice::from_ref`) instead of cloning the fleet.

### 5. Allocation-free query, sorting, and top-k selection

- **Allocation-free case-insensitive compare and search scoring** ([src/api/query.rs](src/api/query.rs)): `cmp_ascii_ci()` compares ASCII-lowercased bytes lazily instead of allocating two `String`s per comparison. `score_tokenized_match_ci()` (`contains_ascii_ci` + primary-before-rest short-circuiting) scores monitor and catalog searches without lowercasing haystacks. Both have randomized differential tests against their reference implementations.
- **Borrowed filtering and `top_k_monitors`** ([src/api/query.rs](src/api/query.rs), [src/api/endpoints.rs](src/api/endpoints.rs)): `filter_monitors` accepts any `Borrow<MonitorRecord>` iterator. `query_monitors_window()` filters by `&MonitorRecord`, selects only `skip + take` via `top_k_monitors()` (`select_nth_unstable_by` + exact tie-break order matching stable sort), and clones only the returned page. `compute_dashboard_overview_sync()` uses `top_k_monitors(..., 5, ...)` for `slowest_monitors`.

### 6. MCP server hot paths and cross-platform portability

- **Cached MCP tool/prompt definitions and direct JSON structs** ([src/mcp/server.rs](src/mcp/server.rs)): `Site24x7McpServer` caches `cached_tools` and `cached_prompts` at construction so `list_tools`/`list_prompts` do not rebuild schemas per call. `list_monitors` calls `query_monitors_window` directly. `discover_site24x7_apis` serializes typed structs (`DiscoverOperationResponse`, `DiscoverOpsResponse`, `DiscoverCatalogOperation`, `DiscoverOpSummary`) with alphabetically ordered fields instead of intermediate `serde_json::Value` trees.
- **Windows compilation support** ([src/daemon/mod.rs](src/daemon/mod.rs)): Gates Unix-socket daemon implementation behind `#[cfg(unix)]` with clean `#[cfg(not(unix))]` error stubs.

## Verification workflow

Run these checks after any code or dependency change:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo test --all-features
cargo build --release
```

To verify byte-exact CLI and MCP output parity against a baseline binary:

```bash
python3 scripts/output_contract.py capture <baseline-bin> /tmp/s247-golden
python3 scripts/output_contract.py compare target/release/s247 /tmp/s247-golden
python3 scripts/output_contract.py bench target/release/s247 --runs 30
```

For large-fleet offline scaling tests, pass `--features bench-fixtures` with `S247_BENCH_FIXTURE_DIR` (never enable `bench-fixtures` in release binaries).
