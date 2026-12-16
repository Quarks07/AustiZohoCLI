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
