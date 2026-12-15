# s247 Native Rust CLI Benchmark Report

> **Generated:** 2026-12-15T06:53:29.991768+00:00
> **Environment:** Darwin 26.5.2 (arm64, Apple M5)
> **Release Binary:** `/Users/austincelestia/.cargo/bin/s247` (**7.16 MB** / 7,503,184 bytes, stripped LTO)
> **Methodology:** 5 runs per workload, measured via `python_perf_counter` and `/usr/bin/time -l` (macOS peak RSS).

## Executive Summary

- **Compact standalone binary:** **7.16 MB** single executable with zero runtime dependencies.
- **Sub-15 ms startup & local compute:** `--help` executes in **5.86 ms** p50; offline mock `dashboard overview` runs in **5.73 ms** p50; full 6-subtask mock RCA completes in **6.65 ms** p50.
- **Minimal memory footprint:** Peak RSS across all workloads is **7.31–19.72 MB**.
- **Single-command live fleet health (cold vs. warm vs. sequential):** `s247 dashboard overview --refresh` finishes in **198.19 ms** p50 vs. **634.71 ms** p50 for sequential 3-command queries (**3.2x faster**). Follow-up reads within the 30s local disk cache hit in **8.95 ms** p50 (**22.14x faster** than cold).
- **Live 6-subtask AIOps RCA (cold `--refresh`):** `s247 rca full` (dependencies, 30d outage patterns, alerting audit, 24h change attribution, maintenance audit, IT automation KB) executes concurrently via `tokio::join!` over HTTP/2 multiplexing in **424.9 ms** p50.

## CLI Latency, Memory & Baseline Comparison

| Workload | Command / Steps | Min (ms) | p50 (ms) | p95 (ms) | Mean (ms) | Peak RSS (MB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1. Startup floor (--help) | `s247 --help` | 5.25 | 5.86 | 6.40 | 5.85 | 7.31 |
| 2. Mock dashboard overview | `s247 dashboard overview --mock` | 5.58 | 5.73 | 6.16 | 5.84 | 9.02 |
| 3. Mock 6-subtask full RCA | `s247 rca full --mock --monitor mon-103 --days 30` | 6.40 | 6.65 | 8.64 | 7.15 | 9.67 |
| 4a. Live dashboard overview (cold --refresh) | `s247 dashboard overview --refresh` | 196.95 | 198.19 | 225.83 | 204.80 | 18.22 |
| 4b. Live dashboard overview (warm 30s cache) | `s247 dashboard overview` | 8.72 | 8.95 | 9.20 | 8.96 | 12.00 |
| 5. Live 6-subtask full RCA (cold --refresh) | `s247 rca full --monitor 77012000000004334 --days 30 --hours 24 --refresh` | 411.03 | 424.90 | 466.00 | 435.63 | 19.72 |
| 6a. Sequential REST baseline | Skipped — credentials sealed in macOS Keychain; see 6b | - | - | - | - | - |
| 6b. Sequential 3-command live CLI baseline (monitors list + monitors groups + events list) | `s247 monitors list` -> `monitors groups` -> `events list` | 629.88 | 634.71 | 725.10 | 668.65 | n/a |

## Reproducibility

```bash
./scripts/benchmark_cli.sh --runs 5 --rca-monitor 77012000000004334
```

Raw machine-readable results are saved to `benchmarks/cli_results.json`.
