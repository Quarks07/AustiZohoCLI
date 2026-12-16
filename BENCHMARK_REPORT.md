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

## Ultra memory pass (Stream A, Linux x86_64)

Measured on Linux x86_64 (`quarks-nas`, 8 cores, load average ~4.5 during final run) with `python3 scripts/output_contract.py bench <bin> --runs 30`. Raw results: [benchmarks/perf_ultra.json](benchmarks/perf_ultra.json) (baseline: master `6450e4a`, `.hymenter/perf/baseline-bench.json`). All 866 output-contract artifacts remained byte-identical (`PASS: 866/866 artifacts byte-identical`).

Changes in this pass: dropped `axum` from runtime (replaced OAuth loopback callback with minimal `tokio` HTTP/1.1 handler), switched `rustls` crypto provider from `aws-lc-rs` to `ring` (`reqwest` `rustls-no-provider`), skipped `EnvFilter` directive parsing when `RUST_LOG` is unset, trimmed unused `rmcp` and `tracing` default features, enabled `mimalloc` `no_thp` plus `mi_option_set` low-footprint settings (`arena_eager_commit=0`, `purge_delay=0`, `arena_reserve=16 MiB`, `allow_thp=0`), switched `[profile.release]` to `opt-level = "s"`, added Linux-GNU-only RELR linking (`-Wl,-z,pack-relative-relocs` in `.cargo/config.toml`), and built the final binary via `./scripts/build_pgo.sh` (3-step LLVM PGO + `-C target-cpu=native` + RELR).

- **Binary size (Linux x86_64, stripped):** `17,938,952` bytes -> **`10,119,120` bytes** (`-43.6%`) with `./scripts/build_pgo.sh` (plain `cargo build --release` without PGO is **`9,605,008` bytes**, `-46.5%`).

| Case | Baseline p50 (ms) | Final p50 (ms) | Delta | Baseline max RSS (KB) | Final max RSS (KB) | Delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `help` | 2.135 | 1.870 | -12.4% | 12,580 | 5,900 | -53.1% |
| `version` | 2.120 | 1.723 | -18.7% | 12,328 | 5,436 | -55.9% |
| `dashboard_overview_mock` | 2.655 | 2.166 | -18.4% | 17,516 | 6,272 | -64.2% |
| `dashboard_overview_mock_json` | 2.756 | 2.132 | -22.6% | 17,404 | 6,140 | -64.7% |
| `monitors_list_mock_json` | 2.760 | 2.783 | +0.8% | 19,252 | 6,196 | -67.8% |
| `events_list_mock` | 2.707 | 2.299 | -15.1% | 19,128 | 6,652 | -65.2% |
| `rca_full_mock` | 2.904 | 2.749 | -5.3% | 18,124 | 7,136 | -60.6% |
| `security_posture_mock_json` | 2.337 | 2.089 | -10.6% | 16,764 | 6,368 | -62.0% |
| `ops_domains` | 5.275 | 4.089 | -22.5% | 22,728 | 6,620 | -70.9% |
| `ops_search` | 5.139 | 4.024 | -21.7% | 22,752 | 6,916 | -69.6% |
| `ops_describe` | 4.806 | 3.718 | -22.6% | 22,728 | 7,176 | -68.4% |
| `ops_list_all_json` | 4.746 | 4.306 | -9.3% | 20,860 | 6,840 | -67.2% |
| `mcp_session_mock` | 12.460 | 11.233 | -9.8% | 31,880 | 11,940 | -62.5% |

*Note: Table 1–4 above remain the original macOS arm64 live/mock measurements. In a back-to-back run against `.hymenter/perf/baseline-s247` in the same load window, `monitors_list_mock_json` p50 improved from `3.073` ms to `2.783` ms (`-9.4%`).*
