# `s247` Performance & Capability Benchmark Report

> Auto-generated from real local and live `site24x7.in` measurements in [benchmarks/cli_results.json](benchmarks/cli_results.json) and [benchmarks/mcp_results.json](benchmarks/mcp_results.json). No secrets, OAuth tokens, or raw `ZOHO_MCP_URL` endpoints are stored in this report.

---

## Executive Summary

- **Sub-millisecond MCP warm queries & 100% cache quota savings:** `s247` serves warm `list_monitors` calls from its 45s in-memory TTL cache in **`0.50 ms` p50** (**`166.1x`** faster than cold `83.07 ms`, **`0` upstream Site24x7 API calls**) and warm `get_triage_snapshot` calls in **`0.85 ms` p50** (**`165.22x`** faster than cold `140.44 ms`).
- **Single-turn parallel composite workflows:** `get_triage_snapshot` (`140.44 ms` cold p50, `~2,226` tokens), `get_monitor_timeline` (`2.46 ms` p50, `~959` tokens), and `run_full_rca` (`427.67 ms` cold / `2.08 ms` warm p50, `~1,526` tokens) collapse multi-endpoint investigations into **1 MCP tool call**.
- **Minimal context window tax:** `tools/list` exposes **29 curated tools** totaling **`29,058` bytes (~`7,265` tokens)** in **`0.28 ms` p50** over local stdio JSON-RPC.
- **Native Rust CLI footprint & speed:** release binary is **`10.24 MB`**, starts in **`6.10 ms` p50** (`8.47 MB` RSS), completes live `dashboard overview` in **`382.10 ms` p50** (**`3.83x` faster** than `1464.33 ms` sequential 3-CLI baseline), executes live 6-subtask AIOps RCA in **`698.41 ms` p50** (`19.34 MB` RSS).
- **Remote Zoho MCP status:** `ZOHO_MCP_URL` was unset during this run (`zoho_mcp_configured: false`), so Zoho MCP columns are marked **Not Run**.

---

## Test Environment & Methodology

| Parameter | Value |
| --- | --- |
| **Generated (UTC)** | `2026-12-16T07:07:10.923993+00:00` |
| **Machine** | `Darwin 26.5.2 (arm64, Apple M5)` |
| **Binary** | `/Users/austincelestia/.cargo/bin/s247` (`10,737,744` bytes / `10.24 MB`) |
| **Live Target Portal** | `https://www.site24x7.in/api` |
| **Target IDs** | Monitor: `77012000000004049`, RCA Monitor: `77012000000004334`, Group: `77012000000004538` |
| **Token Estimate Formula** | `ceil(utf8_bytes / 4)` |
| **MCP Iterations (`--runs`)** | `5` runs per workload |

---

## Table 1: Context Window Overhead (`tools/list`)

| Server | Tool Count | Raw JSON Bytes | Est. Schema Tokens | `p50` (ms) | `p95` (ms) | Reduction |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| **`s247` (Local stdio)** | **29** | **29,058** | **7,265** | **0.28** | **0.51** | — |
| **Zoho MCP (`ZOHO_MCP_URL`)** | Not Run | Not Run | Not Run | Not Run | Not Run | ZOHO_MCP_URL unset |

---

## Table 2: End-to-End MCP Workflow Benchmarks

| Workload | `s247` Tool / Mode | Turns | `p50` (ms) | `p95` (ms) | Payload Bytes | Est. Tokens | Cache / OK | Upstream API Calls | Zoho MCP (`ZOHO_MCP_URL`) | Comparison / Notes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- | --- | --- |
| **B1 — Fleet Health Triage (Cold)** | `get_triage_snapshot` (`refresh=true`) | 1 | **140.44** | 1028.76 | 8,902 | 2,226 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Single parallel call + Rust percentiles |
| **B1 — Fleet Health Triage (Warm)** | `get_triage_snapshot` (`refresh=false`) | 1 | **0.85** | 1.03 | 8,900 | 2,225 | 5/5 cache, 5/5 ok | 0 | Not Run (ZOHO_MCP_URL unset) | **165.22x** faster vs cold `s247` |
| **B2 — Fleet List (Cold)** | `list_monitors` (`refresh=true`) | 1 | **83.07** | 227.21 | 9,711 | 2,428 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Single REST fetch + sort/paginate |
| **B2 — Fleet List (Warm Cache)** | `list_monitors` (`refresh=false`) | 1 | **0.50** | 0.53 | 9,710 | 2,428 | 5/5 cache, 5/5 ok | 0 | Not Run (ZOHO_MCP_URL unset) | **166.1x** faster vs cold; **100% API quota saved** |
| **B3 — Monitor Timeline** | `get_monitor_timeline` (`24h`) | 1 | **2.46** | 128.75 | 3,834 | 959 | 5/5 cache, 5/5 ok | 4 | Not Run (ZOHO_MCP_URL unset) | Parallel `tokio::join!` across 4 endpoints |
| **B4 — Group SLA Compliance** | `get_availability_report` (`7d`) | 1 | **0.74** | 67.55 | 268 | 67 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Deterministic Rust `sla_breached` & margin math |
| **B5 — 6-Subtask AIOps RCA (Cold)** | `run_full_rca` (`30d`, `24h`, `refresh=true`) | 1 | **427.67** | 2578.00 | 6,103 | 1,526 | 0/5 cache, 5/5 ok | Parallel fan-out | Not Run (ZOHO_MCP_URL unset) | All 6 RCA analyzers in 1 turn |
| **B5 — 6-Subtask AIOps RCA (Warm)** | `run_full_rca` (`30d`, `24h`, `refresh=false`) | 1 | **2.08** | 2.63 | 6,102 | 1,526 | 5/5 cache, 5/5 ok | Reuses TTL cache | Not Run (ZOHO_MCP_URL unset) | **205.61x** faster vs cold `s247` |

---

## Table 3: CLI Performance & Footprint

| Benchmark | Command | `min` (ms) | `p50` (ms) | `p95` (ms) | `mean` (ms) | Peak RSS (MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| **1. Startup floor (--help)** | `/Users/austincelestia/.cargo/bin/s247 --help` | 5.91 | **6.10** | 6.94 | 6.29 | 8.47 |
| **2. Mock dashboard overview** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --mock` | 6.24 | **6.37** | 6.51 | 6.38 | 9.62 |
| **3. Mock 6-subtask full RCA** | `/Users/austincelestia/.cargo/bin/s247 rca full --mock --monitor mon-103 --days 30` | 6.70 | **6.95** | 7.70 | 7.09 | 10.23 |
| **4a. Live dashboard overview (cold --refresh)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --refresh` | 320.81 | **382.10** | 419.43 | 373.89 | 18.97 |
| **4b. Live dashboard overview (warm 30s cache)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview` | 7.33 | **7.75** | 10.05 | 8.37 | 10.00 |
| **5. Live 6-subtask full RCA (cold --refresh)** | `/Users/austincelestia/.cargo/bin/s247 rca full --monitor 77012000000004334 --days 30 --hours 24 --refresh` | 613.52 | **698.41** | 845.93 | 726.85 | 19.34 |
| **4c. Live dashboard overview (daemon --refresh)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --refresh` | 94.06 | **103.86** | 127.24 | 110.52 | 11.59 |
| **5b. Live 6-subtask full RCA (daemon --refresh)** | `/Users/austincelestia/.cargo/bin/s247 rca full --monitor 77012000000004334 --days 30 --hours 24 --refresh` | 451.66 | **604.22** | 700.10 | 603.27 | 13.25 |
| **6a. Sequential curl REST baseline** | `/current_status` + `/monitors` + `/monitor_groups` | — | — | — | — | Skipped — credentials sealed in macOS Keychain; see 6b |
| **6b. Sequential 3-command live CLI baseline (monitors list + monitors groups + events list)** | `monitors list` + `monitors groups` + `events list` (`--refresh`) | 1243.45 | **1464.33** | 2652.78 | 1709.22 | — |

---

## Table 4: Functional & Safety Capability Matrix

| Capability | `s247` (Local Rust CLI + MCP) | Zoho MCP (`ZOHO_MCP_URL`) |
| --- | --- | --- |
| **Local Terminal CLI (`table \| json \| csv`)** | Built-in (`monitors`, `dashboard`, `events`, `reports`, `rca`) | Not supported (MCP-only) |
| **Offline Deterministic `--mock` Sandbox** | Full offline fixtures routed through live parsers | Not supported |
| **In-Memory Short-TTL Cache (45s)** | Built-in (`/current_status`, `/monitor_groups`) with `refresh` bypass | No local caching |
| **Composite Parallel `tokio::join!` Tools** | `get_triage_snapshot`, `get_monitor_timeline`, `run_full_rca` | 1-to-1 sequential REST wrappers |
| **Deterministic Rust Math (`p50/p95/p99`, SLA)** | Computed in Rust before returning to LLM | Raw JSON only (LLM must compute) |
| **6-Subtask AIOps RCA Engine** | Dependency blast radius, 30–90d outage patterns, alert audit, audit-log attribution, maintenance audit, IT automation KB | Raw data endpoints only |
| **Write Safety & MCP Tool Annotations** | Read-only `preview_it_automation` (`readOnlyHint=true`); `apply_it_automation` (`destructiveHint=true`) requires `dry_run=false` + `confirm=true` | No local dry-run preview/confirm guardrail |
| **Credential Storage & Auth Resilience** | macOS Keychain / 0600 file + automatic single-flight 401 refresh + HTTP 429 `Retry-After` backoff | Hosted OAuth session managed remotely |

---

## Reproducibility Commands

```bash
# Full live QA (including create -> audit -> GET verify -> unmap -> delete cycle)
./scripts/live_qa.sh --include-write-test

# CLI footprint & latency benchmark
./scripts/benchmark_cli.sh --runs 5

# Local s247 MCP benchmark + auto-regenerate BENCHMARK_REPORT.md
./scripts/benchmark_mcp.py --runs 5

# Head-to-head comparison against remote Zoho MCP
ZOHO_MCP_URL="https://<zoho-mcp-host>/<redacted>" ./scripts/benchmark_mcp.py --runs 5
```

---

## Memory and performance optimization pass (Linux x86_64)

Measured on Linux x86_64 (`quarks-nas`) against the upstream `6450e4a` release baseline with `python3 scripts/output_contract.py bench <bin> --runs 30`, with both binaries staged on the same ext4 filesystem to eliminate tmpfs/ext4 page-folio skew. Raw JSON results: [benchmarks/perf_baseline_linux.json](benchmarks/perf_baseline_linux.json) and [benchmarks/perf_final_linux.json](benchmarks/perf_final_linux.json). All 956 CLI, TTY, error, catalog, and MCP output-contract artifacts matched byte for byte (`PASS: 956/956 artifacts byte-identical`).

### Implemented optimizations

See [AGENTS.md](AGENTS.md) for the complete file-by-file map and parity invariants.

- **Build profile, TLS, and dependencies:** `[profile.release]` uses `opt-level = "s"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, and `strip = true`. Linux GNU builds enable RELR relocations (`-Wl,-z,pack-relative-relocs` in [.cargo/config.toml](.cargo/config.toml)). `reqwest` uses `rustls` with `ring` instead of `aws-lc-rs`, unused `rmcp`/`tracing`/`mimalloc` default features are trimmed, and [scripts/build_pgo.sh](scripts/build_pgo.sh) runs a portable 3-step LLVM PGO build. (`axum` stays in runtime for exact OAuth loopback callback behavior.)
- **Allocator and startup path:** `mimalloc` builds with `no_thp`, and `configure_allocator()` in [src/main.rs](src/main.rs) calls `mi_option_set` before spawning threads (`arena_eager_commit=0`, `purge_delay=0`, `arena_reserve=16 MiB`, `allow_thp=0`). `init_tracing()` skips `EnvFilter` directive parsing when `RUST_LOG` is unset. One-shot CLI commands keep `Site24x7Service` in `ManuallyDrop` ([src/cli/mod.rs](src/cli/mod.rs)) to skip exit teardown.
- **Compile-time static API catalog:** [build.rs](build.rs) decodes `assets/api_catalog.json.gz` at compile time into `&'static` `CatalogOperation` and sorted `CatalogDomains` slices in [src/catalog/mod.rs](src/catalog/mod.rs), removing runtime gzip/JSON parsing and per-row catalog string clones (`OpsSummaryRowRef` in [src/cli/ops_format.rs](src/cli/ops_format.rs)).
- **Single-pass parsing and reduced model heap:** `parse_envelope()` ([src/api/client.rs](src/api/client.rs)) decodes `data` in one pass on `code == 0` with an exact two-pass fallback for errors/nulls. `RawMonitorConfig` ([src/api/models.rs](src/api/models.rs)) uses a hand-written `Deserialize` avoiding serde `Content` buffering, and `RawCurrentStatusMonitor.extra` uses `IgnoredFields` instead of storing unused maps.
- **Shared caches, memoization, and linear indexing:** `ServiceTtlCache`, `get_monitors_metadata_shared()`, `MonitorsMemo`, and `FlattenMemo` ([src/api/endpoints.rs](src/api/endpoints.rs), [src/api/client.rs](src/api/client.rs)) share fleet payloads via `Arc`/`Weak` instead of deep-copying. `build_monitor_groups_from_flat()`, `list_events()`, and [src/api/rca.rs](src/api/rca.rs) replace quadratic group/event scans and fleet clones with single-pass indexes and borrowed slices.
- **Allocation-free sorting, search, top-k, and MCP hot paths:** [src/api/query.rs](src/api/query.rs) compares and scores ASCII case-insensitively without allocating temporary strings and uses `top_k_monitors()` (`select_nth_unstable_by` + exact tie-breaking) for paginated windows and `slowest_monitors`. [src/mcp/server.rs](src/mcp/server.rs) caches `Tool` and `Prompt` schemas at startup, paginates `list_monitors` via `query_monitors_window`, and serializes `discover_site24x7_apis` straight from typed structs.
- **Cross-platform portability:** [src/daemon/mod.rs](src/daemon/mod.rs) gates Unix-socket daemon internals behind `#[cfg(unix)]` so Windows builds and tests pass cleanly.

- **Binary size (Linux x86_64, stripped PGO + `opt-level = "s"` + RELR):** `17,938,952` bytes -> **`10,819,024` bytes** (`-39.7%`).

### Small offline and mock suite (30 runs per case)

| Case | Baseline p50 (ms) | Final p50 (ms) | Delta | Baseline max RSS (KB) | Final max RSS (KB) | Delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `help` | 2.522 | 2.618 | +3.8% | 11,820 | 5,824 | -50.7% |
| `version` | 2.518 | 2.278 | -9.5% | 11,564 | 5,440 | -53.0% |
| `dashboard_overview_mock` | 3.079 | 2.796 | -9.2% | 15,972 | 6,276 | -60.7% |
| `dashboard_overview_mock_json` | 3.049 | 2.738 | -10.2% | 15,828 | 6,272 | -60.4% |
| `monitors_list_mock_json` | 3.046 | 2.854 | -6.3% | 17,896 | 6,292 | -64.8% |
| `events_list_mock` | 2.880 | 2.914 | +1.2% | 17,632 | 6,776 | -61.6% |
| `rca_full_mock` | 3.099 | 3.217 | +3.8% | 16,860 | 7,348 | -56.4% |
| `security_posture_mock_json` | 2.751 | 2.553 | -7.2% | 15,088 | 6,580 | -56.4% |
| `ops_domains` | 5.451 | 2.686 | -50.7% | 21,516 | 6,376 | -70.4% |
| `ops_search` | 6.720 | 2.771 | -58.8% | 21,512 | 5,936 | -72.4% |
| `ops_describe` | 5.008 | 2.479 | -50.5% | 21,384 | 6,124 | -71.4% |
| `ops_list_all_json` | 5.341 | 2.481 | -53.5% | 19,468 | 5,816 | -70.1% |
| `mcp_session_mock` | 17.871 | 11.917 | -33.3% | 30,744 | 11,156 | -63.7% |

### Large-fleet scale suite (`--features bench-fixtures`, 5 runs per case, byte-identical output)

Measured with generated offline fleet payloads (`5,000` and `20,000` monitors) comparing baseline `6450e4a` against the PGO release build. Every case produced identical stdout/stderr (`same-output: yes`).

#### 5,000 monitors (`n5000`)

| Case | Baseline (ms) | Final (ms) | Speedup | Baseline max RSS (KB) | Final max RSS (KB) | RSS Delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `monitors_list_json` | 53.0 | 26.9 | 1.97x | 54,424 | 25,784 | -52.6% |
| `monitors_list_all_csv` | 80.4 | 34.7 | 2.32x | 54,460 | 27,916 | -48.7% |
| `dashboard_overview` | 59.7 | 27.8 | 2.15x | 55,368 | 25,840 | -53.3% |
| `dashboard_by_group_json` | 56.7 | 24.9 | 2.28x | 56,744 | 25,896 | -54.4% |
| `monitors_groups_json` | 24.0 | 14.6 | 1.64x | 39,848 | 15,184 | -61.9% |
| `events_alarms_json` | 23.1 | 13.7 | 1.69x | 42,012 | 14,360 | -65.8% |
| `rca_full` | 137.6 | 37.3 | 3.69x | 92,836 | 37,840 | -59.2% |
| `mcp_30_calls` | 886.5 | 95.1 | **9.32x** | 179,868 | 39,784 | **-77.9%** |

#### 20,000 monitors (`n20000`)

| Case | Baseline (ms) | Final (ms) | Speedup | Baseline max RSS (KB) | Final max RSS (KB) | RSS Delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `monitors_list_json` | 181.4 | 99.7 | 1.82x | 153,648 | 83,640 | -45.6% |
| `monitors_list_all_csv` | 222.6 | 134.2 | 1.66x | 153,768 | 90,288 | -41.3% |
| `dashboard_overview` | 191.6 | 114.2 | 1.68x | 153,656 | 83,628 | -45.6% |
| `dashboard_by_group_json` | 169.3 | 99.0 | 1.71x | 153,004 | 83,936 | -45.1% |
| `monitors_groups_json` | 200.9 | 51.0 | 3.94x | 80,936 | 39,404 | -51.3% |
| `events_alarms_json` | 66.6 | 52.6 | 1.27x | 74,260 | 37,112 | -50.0% |
| `rca_full` | 635.3 | 151.3 | 4.20x | 259,008 | 129,728 | -49.9% |
| `mcp_30_calls` | 5,592.7 | 424.2 | **13.18x** | 606,300 | 129,000 | **-78.7%** |

*Note: Table 1–4 above remain the original macOS arm64 live/mock measurements from upstream `6450e4a`. Cross-platform builds on Windows are supported by the `#[cfg(unix)]` daemon gating in [src/daemon/mod.rs](src/daemon/mod.rs).*
