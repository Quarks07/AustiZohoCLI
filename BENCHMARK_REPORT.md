# `s247` Performance & Capability Benchmark Report

> Auto-generated from real local and live `site24x7.in` measurements in [benchmarks/cli_results.json](benchmarks/cli_results.json) and [benchmarks/mcp_results.json](benchmarks/mcp_results.json). No secrets, OAuth tokens, or raw `ZOHO_MCP_URL` endpoints are stored in this report.

---

## Executive Summary

- **Sub-millisecond MCP warm queries & 100% cache quota savings:** `s247` serves warm `list_monitors` calls from its 45s in-memory TTL cache in **`0.25 ms` p50** (**`294.4x`** faster than cold `73.61 ms`, **`0` upstream Site24x7 API calls**) and warm `get_triage_snapshot` calls in **`88.74 ms` p50** (**`1.01x`** faster than cold `89.54 ms`).
- **Single-turn parallel composite workflows:** `get_triage_snapshot` (`89.54 ms` cold p50, `~2,566` tokens), `get_monitor_timeline` (`119.60 ms` p50, `~958` tokens), and `run_full_rca` (`339.25 ms` cold / `246.85 ms` warm p50, `~1,526` tokens) collapse multi-endpoint investigations into **1 MCP tool call**.
- **Minimal context window tax:** `tools/list` exposes **27 curated tools** totaling **`26,315` bytes (~`6,579` tokens)** in **`0.18 ms` p50** over local stdio JSON-RPC.
- **Native Rust CLI footprint & speed:** release binary is **`10.66 MB`**, starts in **`3.20 ms` p50** (`7.62 MB` RSS), completes live `dashboard overview` in **`201.65 ms` p50** (**`3.15x` faster** than `635.57 ms` sequential 3-CLI baseline), executes live 6-subtask AIOps RCA in **`508.96 ms` p50** (`19.14 MB` RSS).
- **Remote Zoho MCP status:** `ZOHO_MCP_URL` was unset during this run (`zoho_mcp_configured: false`), so Zoho MCP columns are marked **Not Run**.

---

## Test Environment & Methodology

| Parameter | Value |
| --- | --- |
| **Generated (UTC)** | `2026-12-15T11:56:18.839366+00:00` |
| **Machine** | `Darwin 26.5.2 (arm64, Apple M5)` |
| **Binary** | `/Users/austincelestia/.cargo/bin/s247` (`11,176,960` bytes / `10.66 MB`) |
| **Live Target Portal** | `https://www.site24x7.in/api` |
| **Target IDs** | Monitor: `77012000000004049`, RCA Monitor: `77012000000004334`, Group: `77012000000004538` |
| **Token Estimate Formula** | `ceil(utf8_bytes / 4)` |
| **MCP Iterations (`--runs`)** | `5` runs per workload |

---

## Table 1: Context Window Overhead (`tools/list`)

| Server | Tool Count | Raw JSON Bytes | Est. Schema Tokens | `p50` (ms) | `p95` (ms) | Reduction |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| **`s247` (Local stdio)** | **27** | **26,315** | **6,579** | **0.18** | **0.63** | — |
| **Zoho MCP (`ZOHO_MCP_URL`)** | Not Run | Not Run | Not Run | Not Run | Not Run | ZOHO_MCP_URL unset |

---

## Table 2: End-to-End MCP Workflow Benchmarks

| Workload | `s247` Tool / Mode | Turns | `p50` (ms) | `p95` (ms) | Payload Bytes | Est. Tokens | Cache / OK | Upstream API Calls | Zoho MCP (`ZOHO_MCP_URL`) | Comparison / Notes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- | --- | --- |
| **B1 — Fleet Health Triage (Cold)** | `get_triage_snapshot` (`refresh=true`) | 1 | **89.54** | 202.03 | 10,264 | 2,566 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Single parallel call + Rust percentiles |
| **B1 — Fleet Health Triage (Warm)** | `get_triage_snapshot` (`refresh=false`) | 1 | **88.74** | 91.71 | 10,262 | 2,566 | 5/5 cache, 5/5 ok | 0 | Not Run (ZOHO_MCP_URL unset) | **1.01x** faster vs cold `s247` |
| **B2 — Fleet List (Cold)** | `list_monitors` (`refresh=true`) | 1 | **73.61** | 80.46 | 9,697 | 2,425 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Single REST fetch + sort/paginate |
| **B2 — Fleet List (Warm Cache)** | `list_monitors` (`refresh=false`) | 1 | **0.25** | 0.28 | 9,696 | 2,424 | 5/5 cache, 5/5 ok | 0 | Not Run (ZOHO_MCP_URL unset) | **294.4x** faster vs cold; **100% API quota saved** |
| **B3 — Monitor Timeline** | `get_monitor_timeline` (`24h`) | 1 | **119.60** | 168.90 | 3,831 | 958 | 5/5 cache, 5/5 ok | 4 | Not Run (ZOHO_MCP_URL unset) | Parallel `tokio::join!` across 4 endpoints |
| **B4 — Group SLA Compliance** | `get_availability_report` (`7d`) | 1 | **86.44** | 87.29 | 268 | 67 | 0/5 cache, 5/5 ok | 1 | Not Run (ZOHO_MCP_URL unset) | Deterministic Rust `sla_breached` & margin math |
| **B5 — 6-Subtask AIOps RCA (Cold)** | `run_full_rca` (`30d`, `24h`, `refresh=true`) | 1 | **339.25** | 355.11 | 6,103 | 1,526 | 0/5 cache, 5/5 ok | Parallel fan-out | Not Run (ZOHO_MCP_URL unset) | All 6 RCA analyzers in 1 turn |
| **B5 — 6-Subtask AIOps RCA (Warm)** | `run_full_rca` (`30d`, `24h`, `refresh=false`) | 1 | **246.85** | 294.55 | 6,102 | 1,526 | 5/5 cache, 5/5 ok | Reuses TTL cache | Not Run (ZOHO_MCP_URL unset) | **1.37x** faster vs cold `s247` |

---

## Table 3: CLI Performance & Footprint

| Benchmark | Command | `min` (ms) | `p50` (ms) | `p95` (ms) | `mean` (ms) | Peak RSS (MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| **1. Startup floor (--help)** | `/Users/austincelestia/.cargo/bin/s247 --help` | 2.92 | **3.20** | 3.38 | 3.17 | 7.62 |
| **2. Mock dashboard overview** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --mock` | 3.56 | **3.89** | 4.11 | 3.88 | 9.95 |
| **3. Mock 6-subtask full RCA** | `/Users/austincelestia/.cargo/bin/s247 rca full --mock --monitor mon-103 --days 30` | 3.52 | **3.69** | 4.39 | 3.88 | 10.84 |
| **4a. Live dashboard overview (cold --refresh)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview --refresh` | 197.88 | **201.65** | 211.45 | 204.68 | 17.03 |
| **4b. Live dashboard overview (warm 30s cache)** | `/Users/austincelestia/.cargo/bin/s247 dashboard overview` | 4.04 | **4.35** | 4.60 | 4.36 | 10.91 |
| **5. Live 6-subtask full RCA (cold --refresh)** | `/Users/austincelestia/.cargo/bin/s247 rca full --monitor 77012000000004334 --days 30 --hours 24 --refresh` | 464.83 | **508.96** | 539.01 | 502.55 | 19.14 |
| **6a. Sequential curl REST baseline** | `/current_status` + `/monitors` + `/monitor_groups` | — | — | — | — | Skipped — credentials sealed in macOS Keychain; see 6b |
| **6b. Sequential 3-command live CLI baseline (monitors list + monitors groups + events list)** | `monitors list` + `monitors groups` + `events list` (`--refresh`) | 612.08 | **635.57** | 673.66 | 644.01 | — |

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
