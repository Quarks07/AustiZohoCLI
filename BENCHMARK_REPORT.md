# `s247` Performance & Capability Benchmark Report

> Auto-generated from real local and live `site24x7.in` measurements in [benchmarks/cli_results.json](benchmarks/cli_results.json) and [benchmarks/mcp_results.json](benchmarks/mcp_results.json). No secrets, OAuth tokens, or raw `ZOHO_MCP_URL` endpoints are stored in this report.

---

## Executive Summary

- **Sub-millisecond MCP warm queries & 100% cache quota savings:** `s247` serves warm `list_monitors` calls from its 45s in-memory TTL cache in **`0.43 ms` p50** (**`151.4x`** faster than cold `65.10 ms`, **`0` upstream Site24x7 API calls**) and warm `get_triage_snapshot` calls in **`69.43 ms` p50** (**`1.02x`** faster than cold `70.96 ms`).
- **Single-turn parallel composite workflows:** `get_triage_snapshot` (`70.96 ms` cold p50, `~2,369` tokens), `get_monitor_timeline` (`87.39 ms` p50, `~958` tokens), and `run_full_rca` (`335.14 ms` cold / `232.24 ms` warm p50, `~1,526` tokens) collapse multi-endpoint investigations into **1 MCP tool call**.
- **Minimal context window tax:** `tools/list` exposes **29 curated tools** totaling **`29,058` bytes (~`7,265` tokens)** in **`0.27 ms` p50** over local stdio JSON-RPC.
- **Native Rust CLI footprint & speed:** release binary is **`10.97 MB`**, starts in **`9.65 ms` p50** (`8.06 MB` RSS), completes live `dashboard overview` in **`201.84 ms` p50** (**`2.8x` faster** than `565.09 ms` sequential 3-CLI baseline), executes live 6-subtask AIOps RCA in **`465.13 ms` p50** (`19.31 MB` RSS).
- **Remote Zoho MCP status:** `ZOHO_MCP_URL` was unset during this run (`zoho_mcp_configured: false`), so Zoho MCP columns are marked **Not Run**.

---

## Test Environment & Methodology

| Parameter | Value |
| --- | --- |
| **Generated (UTC)** | `2026-12-16T05:35:41.135918+00:00` |
| **Machine** | `Darwin 26.5.2 (arm64, Apple M5)` |
| **Binary** | `/Users/austincelestia/.cargo/bin/s247` (`11,507,616` bytes / `10.97 MB`) |
| **Live Target Portal** | `https://www.site24x7.in/api` |
| **Target IDs** | Monitor: `77012000000004049`, RCA Monitor: `77012000000004334`, Group: `77012000000004538` |
| **Token Estimate Formula** | `ceil(utf8_bytes / 4)` |
| **MCP Iterations (`--runs`)** | `5` runs per workload |

---

## Table 1: Context Window Overhead (`tools/list`)

| Server | Tool Count | Raw JSON Bytes | Est. Schema Tokens | `p50` (ms) | `p95` (ms) | Reduction |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| **`s247` (Local stdio)** | **29** | **29,058** | **7,265** | **0.27** | **0.92** | — |
| **Zoho MCP (`ZOHO_MCP_URL`)** | Not Run | Not Run | Not Run | Not Run | Not Run | ZOHO_MCP_URL unset |

---

## Table 2: End-to-End MCP Workflow Benchmarks

| Workload | `s247` Tool / Mode | Turns | `p50` (ms) | `p95` (ms) | Payload Bytes | Est. Tokens | Cache / OK | Upstream API Calls | Zoho MCP (`ZOHO_MCP_URL`) | Comparison / Notes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- | --- | --- |
| **B1 — Fleet Health Triage (Cold)** | `get_triage_snapshot` (`refresh=true`) | 1 | **70.96** | 155.32 | 9,473 | 2,369 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Single parallel call + Rust percentiles |
| **B1 — Fleet Health Triage (Warm)** | `get_triage_snapshot` (`refresh=false`) | 1 | **69.43** | 74.92 | 9,471 | 2,368 | 5/5 cache, 5/5 ok | 0 | Not Run (ZOHO_MCP_URL unset) | **1.02x** faster vs cold `s247` |
| **B2 — Fleet List (Cold)** | `list_monitors` (`refresh=true`) | 1 | **65.10** | 76.14 | 9,705 | 2,427 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Single REST fetch + sort/paginate |
| **B2 — Fleet List (Warm Cache)** | `list_monitors` (`refresh=false`) | 1 | **0.43** | 0.46 | 9,704 | 2,426 | 5/5 cache, 5/5 ok | 0 | Not Run (ZOHO_MCP_URL unset) | **151.4x** faster vs cold; **100% API quota saved** |
| **B3 — Monitor Timeline** | `get_monitor_timeline` (`24h`) | 1 | **87.39** | 141.43 | 3,831 | 958 | 5/5 cache, 5/5 ok | 4 | Not Run (ZOHO_MCP_URL unset) | Parallel `tokio::join!` across 4 endpoints |
| **B4 — Group SLA Compliance** | `get_availability_report` (`7d`) | 1 | **85.02** | 91.75 | 268 | 67 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Deterministic Rust `sla_breached` & margin math |
| **B5 — 6-Subtask AIOps RCA (Cold)** | `run_full_rca` (`30d`, `24h`, `refresh=true`) | 1 | **335.14** | 366.72 | 6,103 | 1,526 | 0/5 cache, 5/5 ok | Parallel fan-out | Not Run (ZOHO_MCP_URL unset) | All 6 RCA analyzers in 1 turn |
| **B5 — 6-Subtask AIOps RCA (Warm)** | `run_full_rca` (`30d`, `24h`, `refresh=false`) | 1 | **232.24** | 322.68 | 6,102 | 1,526 | 5/5 cache, 5/5 ok | Reuses TTL cache | Not Run (ZOHO_MCP_URL unset) | **1.44x** faster vs cold `s247` |

---

## Table 3: CLI Performance & Footprint

| Benchmark | Command | `min` (ms) | `p50` (ms) | `p95` (ms) | `mean` (ms) | Peak RSS (MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| **1. Startup floor (--help)** | `/Users/austincelestia/.cargo/bin/s247 --help` | 9.12 | **9.65** | 10.81 | 9.81 | 8.06 |
| **2. Mock dashboard overview** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --mock` | 11.77 | **12.39** | 16.73 | 13.43 | 10.19 |
| **3. Mock 6-subtask full RCA** | `/Users/austincelestia/.cargo/bin/s247 rca full --mock --monitor mon-103 --days 30` | 7.50 | **8.28** | 9.06 | 8.30 | 11.06 |
| **4a. Live dashboard overview (cold --refresh)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --refresh` | 189.36 | **201.84** | 209.57 | 200.86 | 17.33 |
| **4b. Live dashboard overview (warm 30s cache)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview` | 7.18 | **7.47** | 7.89 | 7.57 | 11.06 |
| **5. Live 6-subtask full RCA (cold --refresh)** | `/Users/austincelestia/.cargo/bin/s247 rca full --monitor 77012000000004334 --days 30 --hours 24 --refresh` | 437.89 | **465.13** | 507.89 | 473.76 | 19.31 |
| **6a. Sequential curl REST baseline** | `/current_status` + `/monitors` + `/monitor_groups` | — | — | — | — | Skipped — credentials sealed in macOS Keychain; see 6b |
| **6b. Sequential 3-command live CLI baseline (monitors list + monitors groups + events list)** | `monitors list` + `monitors groups` + `events list` (`--refresh`) | 559.82 | **565.09** | 571.97 | 566.10 | — |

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
