# `s247` CLI End-to-End Validation Report

> Generated cleanly at `2026-12-15T07:19:31.694540+00:00` against live `site24x7.in` and offline `--mock` fixtures. Zero OAuth tokens or client secrets are stored in this report.

---

## Executive Summary

- **Overall Result:** **34/34 checks PASSED (`0` FAIL)**
- **Live CLI Coverage:** **23/23 live subcommands** executed cleanly across `auth`, `dashboard`, `monitors`, `events`, `reports`, and `rca` (plus non-mutating write dry-run guardrails)
- **Data Accuracy Parity:** Fleet counts, status math, independent Python `min`/`p50`/`p95`/`p99`/`mean` calculations, and Group SLA breach/margin math all verified

---

## Validation Summary by Pillar

| Pillar | Passed | Total | Status |
| --- | ---: | ---: | --- |
| **Pillar 1: Live CLI Matrix & Safety** | 25 | 25 | **PASS** |
| **Pillar 2: Data Accuracy Audit** | 3 | 3 | **PASS** |
| **Pillar 3: CLI Contract & Edge Cases** | 5 | 5 | **PASS** |
| **Pillar 4: Security & Hygiene** | 1 | 1 | **PASS** |

---

## Ground-Truth Data Accuracy Parity Table

| Check | `s247` Output | Independent Reference (`Python`) | Parity |
| --- | --- | --- | --- |
| **Fleet Count & Status Parity** | total=56 (Up=54, ConfigErr=1, Down=0) | dashboard=56, by-type sum=56, failing=2 | **PASS** |
| **Latency Percentiles (n=46)** | p50=65.5, p95=4379.5, p99=4644.15, mean=807.37 | Python min=4.0, p50=65.5, p95=4379.5, p99=4644.15, mean=807.37 | **PASS** |
| **Group SLA Compliance (77012000000004538, 7d @ 99.9%)** | avail=99.973%, breached=False, margin=0.073% | avail=99.973%, breached=False, margin=0.073% | **PASS** |

---

## Detailed Check Matrix

| Status | Pillar | Check | Details |
| --- | --- | --- | --- |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `auth verify` | JSON ok (165 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `dashboard overview` | JSON ok (6541 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `dashboard by-group` | JSON ok (2021 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `dashboard by-type` | JSON ok (961 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `monitors list` | JSON ok (21677 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `monitors get` | JSON ok (1306 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `monitors groups` | JSON ok (176 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `events list` | JSON ok (694 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `events alarms` | JSON ok (299 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `events outages` | JSON ok (65 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `reports availability --monitor` | JSON ok (272 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `reports availability --group` | JSON ok (269 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `reports performance` | JSON ok (224 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `reports summary` | JSON ok (220 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `reports outages` | JSON ok (65 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `reports logs` | JSON ok (963 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `rca deps` | JSON ok (769 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `rca outages` | JSON ok (298 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `rca alerting` | JSON ok (2995 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `rca activity` | JSON ok (763 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `rca maintenance` | JSON ok (432 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `rca automation audit` | JSON ok (1171 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | live `rca full` | JSON ok (6102 bytes) |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | Safety guardrail: `rca automation apply` defaults to dry-run without `--confirm` | executed=False, dry_run=True |
| **PASS** | Pillar 1: Live CLI Matrix & Safety | Safety guardrail: audit confirms 0 dry-run automations persisted | 0 unintended automations in Site24x7 account |
| **PASS** | Pillar 2: Data Accuracy Audit | Fleet count, status sum, and by-type parity | total=56, up=54, failing=2, by-type=56 |
| **PASS** | Pillar 2: Data Accuracy Audit | Response-time min/p50/p95/p99/mean independent math audit | s247=(65.5/4379.5/4644.15) vs python=(65.5/4379.5/4644.15) tol<=0.5ms |
| **PASS** | Pillar 2: Data Accuracy Audit | Group SLA breach & margin deterministic math audit | avail=99.973% breached=False margin=0.073% |
| **PASS** | Pillar 3: CLI Contract & Edge Cases | JSON stdout cleanliness (zero ANSI/logs across 6 live commands) | errors=6/6 strict valid JSON |
| **PASS** | Pillar 3: CLI Contract & Edge Cases | CSV RFC-4180 structural integrity (4 commands) | errors=4/4 uniform header & row width |
| **PASS** | Pillar 3: CLI Contract & Edge Cases | Pagination disjointness & name asc/desc sort invariants | p1=5 p2=5 disjoint=True sorted_n=56 |
| **PASS** | Pillar 3: CLI Contract & Edge Cases | Adversarial edge-case inputs (7 cases, non-zero exit, 0 panics) | errors=7/7 clean non-zero exits with 0 panics |
| **PASS** | Pillar 3: CLI Contract & Edge Cases | Offline --mock mode suite across 5 domains | errors=5/5 mock JSON passes |
| **PASS** | Pillar 4: Security & Hygiene | Zero secrets or OAuth tokens leaked in CLI outputs & repo reports | findings=0 leaks across captures & reports |

---

## Reproducibility

```bash
# Full 4-pillar CLI validation against live site24x7.in + offline mock
./scripts/validate_all.py
```
