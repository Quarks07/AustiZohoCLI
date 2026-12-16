# `s247` Performance & Capability Benchmark Report

> Auto-generated from real local and live `site24x7.in` measurements in [benchmarks/cli_results.json](benchmarks/cli_results.json) and [benchmarks/mcp_results.json](benchmarks/mcp_results.json). No secrets, OAuth tokens, or raw `ZOHO_MCP_URL` endpoints are stored in this report.

---

## Executive Summary

- **Sub-millisecond MCP warm queries & 100% cache quota savings:** `s247` serves warm `list_monitors` calls from its 45s in-memory TTL cache in **`0.27 ms` p50** (**`247.2x`** faster than cold `66.75 ms`, **`0` upstream Site24x7 API calls**) and warm `get_triage_snapshot` calls in **`0.71 ms` p50** (**`131.7x`** faster than cold `93.51 ms`).
- **Single-turn parallel composite workflows:** `get_triage_snapshot` (`93.51 ms` cold p50, `~2,244` tokens), `get_monitor_timeline` (`1.52 ms` p50, `~958` tokens), and `run_full_rca` (`280.01 ms` cold / `2.04 ms` warm p50, `~1,526` tokens) collapse multi-endpoint investigations into **1 MCP tool call**.
- **Minimal context window tax:** `tools/list` exposes **29 curated tools** totaling **`29,058` bytes (~`7,265` tokens)** in **`0.29 ms` p50** over local stdio JSON-RPC.
- **Native Rust CLI footprint & speed:** release binary is **`11.26 MB`**, starts in **`5.78 ms` p50** (`8.47 MB` RSS), completes live `dashboard overview` in **`194.60 ms` p50** (**`3.14x` faster** than `610.24 ms` sequential 3-CLI baseline), executes live 6-subtask AIOps RCA in **`473.79 ms` p50** (`19.73 MB` RSS).
- **Remote Zoho MCP status:** `ZOHO_MCP_URL` was unset during this run (`zoho_mcp_configured: false`), so Zoho MCP columns are marked **Not Run**.

---

## Test Environment & Methodology

| Parameter | Value |
| --- | --- |
| **Generated (UTC)** | `2026-12-16T06:05:26.892658+00:00` |
| **Machine** | `Darwin 26.5.2 (arm64, Apple M5)` |
| **Binary** | `/Users/austincelestia/.cargo/bin/s247` (`11,808,160` bytes / `11.26 MB`) |
| **Live Target Portal** | `https://www.site24x7.in/api` |
| **Target IDs** | Monitor: `77012000000004049`, RCA Monitor: `77012000000004334`, Group: `77012000000004538` |
| **Token Estimate Formula** | `ceil(utf8_bytes / 4)` |
| **MCP Iterations (`--runs`)** | `5` runs per workload |

---

## Table 1: Context Window Overhead (`tools/list`)

| Server | Tool Count | Raw JSON Bytes | Est. Schema Tokens | `p50` (ms) | `p95` (ms) | Reduction |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| **`s247` (Local stdio)** | **29** | **29,058** | **7,265** | **0.29** | **1.18** | — |
| **Zoho MCP (`ZOHO_MCP_URL`)** | Not Run | Not Run | Not Run | Not Run | Not Run | ZOHO_MCP_URL unset |

---

## Table 2: End-to-End MCP Workflow Benchmarks

| Workload | `s247` Tool / Mode | Turns | `p50` (ms) | `p95` (ms) | Payload Bytes | Est. Tokens | Cache / OK | Upstream API Calls | Zoho MCP (`ZOHO_MCP_URL`) | Comparison / Notes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- | --- | --- |
| **B1 — Fleet Health Triage (Cold)** | `get_triage_snapshot` (`refresh=true`) | 1 | **93.51** | 189.78 | 8,973 | 2,244 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Single parallel call + Rust percentiles |
| **B1 — Fleet Health Triage (Warm)** | `get_triage_snapshot` (`refresh=false`) | 1 | **0.71** | 0.77 | 8,971 | 2,243 | 5/5 cache, 5/5 ok | 0 | Not Run (ZOHO_MCP_URL unset) | **131.7x** faster vs cold `s247` |
| **B2 — Fleet List (Cold)** | `list_monitors` (`refresh=true`) | 1 | **66.75** | 82.51 | 9,704 | 2,426 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Single REST fetch + sort/paginate |
| **B2 — Fleet List (Warm Cache)** | `list_monitors` (`refresh=false`) | 1 | **0.27** | 0.30 | 9,703 | 2,426 | 5/5 cache, 5/5 ok | 0 | Not Run (ZOHO_MCP_URL unset) | **247.2x** faster vs cold; **100% API quota saved** |
| **B3 — Monitor Timeline** | `get_monitor_timeline` (`24h`) | 1 | **1.52** | 150.82 | 3,832 | 958 | 5/5 cache, 5/5 ok | 4 | Not Run (ZOHO_MCP_URL unset) | Parallel `tokio::join!` across 4 endpoints |
| **B4 — Group SLA Compliance** | `get_availability_report` (`7d`) | 1 | **0.43** | 83.68 | 268 | 67 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Deterministic Rust `sla_breached` & margin math |
| **B5 — 6-Subtask AIOps RCA (Cold)** | `run_full_rca` (`30d`, `24h`, `refresh=true`) | 1 | **280.01** | 310.07 | 6,103 | 1,526 | 0/5 cache, 5/5 ok | Parallel fan-out | Not Run (ZOHO_MCP_URL unset) | All 6 RCA analyzers in 1 turn |
| **B5 — 6-Subtask AIOps RCA (Warm)** | `run_full_rca` (`30d`, `24h`, `refresh=false`) | 1 | **2.04** | 2.22 | 6,102 | 1,526 | 5/5 cache, 5/5 ok | Reuses TTL cache | Not Run (ZOHO_MCP_URL unset) | **137.26x** faster vs cold `s247` |

---

## Table 3: CLI Performance & Footprint

| Benchmark | Command | `min` (ms) | `p50` (ms) | `p95` (ms) | `mean` (ms) | Peak RSS (MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| **1. Startup floor (--help)** | `/Users/austincelestia/.cargo/bin/s247 --help` | 5.56 | **5.78** | 6.67 | 6.04 | 8.47 |
| **2. Mock dashboard overview** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --mock` | 5.77 | **6.01** | 6.20 | 6.03 | 10.34 |
| **3. Mock 6-subtask full RCA** | `/Users/austincelestia/.cargo/bin/s247 rca full --mock --monitor mon-103 --days 30` | 6.12 | **6.83** | 7.21 | 6.78 | 11.11 |
| **4a. Live dashboard overview (cold --refresh)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --refresh` | 189.38 | **194.60** | 200.20 | 194.77 | 18.14 |
| **4b. Live dashboard overview (warm 30s cache)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview` | 6.74 | **7.30** | 7.70 | 7.19 | 10.08 |
| **5. Live 6-subtask full RCA (cold --refresh)** | `/Users/austincelestia/.cargo/bin/s247 rca full --monitor 77012000000004334 --days 30 --hours 24 --refresh` | 424.46 | **473.79** | 490.44 | 464.60 | 19.73 |
| **4c. Live dashboard overview (daemon --refresh)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --refresh` | 87.61 | **97.60** | 107.46 | 96.80 | 11.81 |
| **5b. Live 6-subtask full RCA (daemon --refresh)** | `/Users/austincelestia/.cargo/bin/s247 rca full --monitor 77012000000004334 --days 30 --hours 24 --refresh` | 340.14 | **367.17** | 457.78 | 385.63 | 13.61 |
| **6a. Sequential curl REST baseline** | `/current_status` + `/monitors` + `/monitor_groups` | — | — | — | — | Skipped — credentials sealed in macOS Keychain; see 6b |
| **6b. Sequential 3-command live CLI baseline (monitors list + monitors groups + events list)** | `monitors list` + `monitors groups` + `events list` (`--refresh`) | 554.40 | **610.24** | 637.57 | 608.24 | — |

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
