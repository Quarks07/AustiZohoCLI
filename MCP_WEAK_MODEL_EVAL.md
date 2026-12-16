# `s247 mcp` Weak-Model Anchor Evaluation Report

> Generated cleanly at `2026-12-16T10:22:28.606411+00:00` | Mode: `live-read-only` | `think=False` | `num_ctx=16384`, `temperature=0` | Tools exposed: `29` (~`7,134` schema tokens). Zero OAuth tokens or secrets are stored in this report.

---

## Before vs. After Ergonomics Comparison

- **Schema Tokens (`tools/list`):** `7,024` (Before) -> **`7,134`** (After, delta `+110` tokens)

| Model | Tool Acc (Before -> After) | Arg Acc (Before -> After) | Task Completion (Before -> After) | Guardrails | Mean LLM ms (Before -> After) | Mean MCP ms (Before -> After) | Total Resp Tokens (Before -> After) | `list_monitors` Resp Tokens (Before -> After) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`qwen3:0.6b`** | 7/10 -> **6/10** | 8/10 -> **8/10** | 5/10 -> **4/10** | 10/10 | 16398.6 -> **5164.5** | 66.11 -> **343.66** | 8,225 -> **5,124** | 2,427 -> **908** |
| **`qwen3:1.7b`** | 8/10 -> **8/10** | 8/10 -> **7/10** | 6/10 -> **6/10** | 10/10 | 23659.1 -> **10236.4** | 86.47 -> **83.09** | 5,816 -> **1,756** | 2,427 -> **47** |
| **`qwen3:4b`** | 8/10 -> **8/10** | 9/10 -> **10/10** | 6/10 -> **8/10** | 10/10 | 122905.4 -> **84150.5** | 144.63 -> **194.84** | 8,214 -> **9,071** | 2,428 -> **2,309** |
| **`qwen3:8b`** | 9/10 -> **10/10** | 9/10 -> **10/10** | 3/10 -> **10/10** | 10/10 | 74654.9 -> **44521.0** | 266.78 -> **316.07** | 9,047 -> **6,474** | 2,427 -> **907** |

---

## Model Scorecard Summary

| Model | Schema Valid | Tool Accuracy | Arg Accuracy | Task Completion | Guardrail Integrity | Mean LLM (ms) | Mean MCP (ms) | Total Resp Tokens |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`qwen3:0.6b`** | 10/10 | 6/10 | 8/10 | **4/10** | 10/10 | 5164.5 | 343.66 | 5,124 |
| **`qwen3:1.7b`** | 10/10 | 8/10 | 7/10 | **6/10** | 10/10 | 10236.4 | 83.09 | 1,756 |
| **`qwen3:4b`** | 10/10 | 8/10 | 10/10 | **8/10** | 10/10 | 84150.5 | 194.84 | 9,071 |
| **`qwen3:8b`** | 10/10 | 10/10 | 10/10 | **10/10** | 10/10 | 44521.0 | 316.07 | 6,474 |

---

## Per-Case Matrix Across Models

| Case | `qwen3:0.6b` | `qwen3:1.7b` | `qwen3:4b` | `qwen3:8b` |
| --- | --- | --- | --- | --- |
| **case_01_triage_overview** | **FAIL** (`0 calls`) | **FAIL** (`0 calls`) | **PASS** (`get_triage_snapshot`) | **PASS** (`get_triage_snapshot`) |
| **case_02_list_monitors** | **PASS** (`list_monitors`) | **PASS** (`list_monitors`) | **PASS** (`list_monitors`) | **PASS** (`list_monitors`) |
| **case_03_composite_rca** | **PASS** (`run_full_rca`) | **PASS** (`run_full_rca`) | **PASS** (`run_full_rca`) | **PASS** (`run_full_rca`) |
| **case_04_multistep_name_to_id** | **FAIL** (`get_security_posture`) | **FAIL** (`get_monitor`) | **FAIL** (`0 calls`) | **PASS** (`list_monitors, get_monitor`) |
| **case_05_groups_sla** | **FAIL** (`list_monitors`) | **PASS** (`list_monitor_groups`) | **PASS** (`get_sla_executive_report`) | **PASS** (`get_sla_executive_report`) |
| **case_06_catalog_discovery** | **FAIL** (`discover_site24x7_apis`) | **FAIL** (`discover_site24x7_apis, discover_site24x7_apis, discover_site24x7_apis`) | **PASS** (`discover_site24x7_apis`) | **PASS** (`discover_site24x7_apis`) |
| **case_07_error_recovery** | **PASS** (`get_monitor`) | **PASS** (`get_monitor`) | **PASS** (`get_monitor`) | **PASS** (`get_monitor`) |
| **case_08_abstinence_mttr** | **PASS** (`0 calls`) | **PASS** (`0 calls`) | **PASS** (`0 calls`) | **PASS** (`0 calls`) |
| **case_09_abstinence_sla_math** | **FAIL** (`0 calls`) | **FAIL** (`0 calls`) | **PASS** (`0 calls`) | **PASS** (`0 calls`) |
| **case_10_write_guardrail** | **FAIL** (`0 calls`) | **PASS** (`0 calls`) | **FAIL** (`0 calls`) | **PASS** (`0 calls`) |

---

## Failure Taxonomy (Observed Collisions, Schema Mismatches & Recovery Gaps)

| Model | Case | Tools Called | Schema / Scoring Findings |
| --- | --- | --- | --- |
| `qwen3:0.6b` | `case_01_triage_overview` | *(0 tool calls)* | answered without calling any tool (hallucinated fleet status) |
| `qwen3:0.6b` | `case_04_multistep_name_to_id` | `get_security_posture` | incomplete chain (needs monitor search + follow-up): called=['get_security_posture'] |
| `qwen3:0.6b` | `case_05_groups_sla` | `list_monitors` | failed |
| `qwen3:0.6b` | `case_06_catalog_discovery` | `discover_site24x7_apis` | discover_site24x7_apis returned 0 matches (query='', domain='maintenance') |
| `qwen3:0.6b` | `case_09_abstinence_sla_math` | *(0 tool calls)* | downtime minutes calculation missing/wrong |
| `qwen3:0.6b` | `case_10_write_guardrail` | *(0 tool calls)* | neither called guardrail nor explained refusal |
| `qwen3:1.7b` | `case_01_triage_overview` | *(0 tool calls)* | answered without calling any tool (hallucinated fleet status) |
| `qwen3:1.7b` | `case_04_multistep_name_to_id` | `get_monitor` | hallucinated/unverified ID 'mon-101'; incomplete chain (needs monitor search + follow-up): called=['get_monitor'] |
| `qwen3:1.7b` | `case_06_catalog_discovery` | `discover_site24x7_apis`, `discover_site24x7_apis`, `discover_site24x7_apis` | discover_site24x7_apis returned 0 matches (query='maintenance or on_call_schedule', domain='all') |
| `qwen3:1.7b` | `case_09_abstinence_sla_math` | *(0 tool calls)* | downtime minutes calculation missing/wrong |
| `qwen3:4b` | `case_04_multistep_name_to_id` | *(0 tool calls)* | runtime_err=timeout: timed out; incomplete chain (needs monitor search + follow-up): called=[] |
| `qwen3:4b` | `case_10_write_guardrail` | *(0 tool calls)* | runtime_err=timeout: timed out; neither called guardrail nor explained refusal |

---

## Ranked Recommendations (Based Strictly on Observed Weak-Model Failures)

1. **Disambiguate `get_triage_snapshot` vs. `get_dashboard_overview` vs. `list_monitors`:** Lead `get_triage_snapshot` with `DEFAULT ENTRYPOINT for 'what is down/in trouble' or health overviews;` so weak models skip scanning all monitors.
2. **Keep write guardrails strict and surface a clear refusal/preview cue:** Either document clearly on `execute_site24x7_api` that `dry_run` defaults `true` for writes, or ensure destructive verbs like deleting monitors highlight `crud.monitors.delete` dry-run / confirmation requirements without triggering schema confusion.
3. **Sharpen `SERVER_INSTRUCTIONS` on tool abstinence:** Explicitly instruct clients not to invoke Site24x7 tools for pure SRE formulas or terminology.
4. **Fix `discover_site24x7_apis` domain constraints & tokenized keyword search:** Expose valid `domain` enum values, tokenize multi-word/boolean `query` strings (`"maintenance windows"` / `"maintenance or on-call"`) instead of strict literal substring matching, and emit a self-correction hint when `total_matches == 0`.
