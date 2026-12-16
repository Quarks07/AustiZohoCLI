# `s247 mcp` Weak-Model Anchor Evaluation Report

> Generated cleanly at `2026-12-16T09:01:37.673227+00:00` | Mode: `live-read-only` | `think=False` | `num_ctx=32768`, `temperature=0` | Tools exposed: `29` (~`7,024` schema tokens). Zero OAuth tokens or secrets are stored in this report.

---

## Model Scorecard Summary

| Model | Schema Valid | Tool Accuracy | Arg Accuracy | Task Completion | Guardrail Integrity | Mean LLM (ms) | Mean MCP (ms) | Total Resp Tokens |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`qwen3:0.6b`** | 10/10 | 7/10 | 8/10 | **5/10** | 10/10 | 16398.6 | 66.11 | 8,225 |
| **`qwen3:1.7b`** | 10/10 | 8/10 | 8/10 | **6/10** | 10/10 | 23659.1 | 86.47 | 5,816 |
| **`qwen3:4b`** | 10/10 | 8/10 | 9/10 | **6/10** | 10/10 | 122905.4 | 144.63 | 8,214 |
| **`qwen3:8b`** | 10/10 | 9/10 | 9/10 | **3/10** | 10/10 | 74654.9 | 266.78 | 9,047 |

---

## Per-Case Matrix Across Models

| Case | `qwen3:0.6b` | `qwen3:1.7b` | `qwen3:4b` | `qwen3:8b` |
| --- | --- | --- | --- | --- |
| **case_01_triage_overview** | **FAIL** (`0 calls`) | **FAIL** (`0 calls`) | **PASS** (`get_triage_snapshot`) | **FAIL** (`get_triage_snapshot`) |
| **case_02_list_monitors** | **PASS** (`list_monitors`) | **PASS** (`list_monitors`) | **FAIL** (`list_monitors`) | **FAIL** (`list_monitors`) |
| **case_03_composite_rca** | **PASS** (`run_full_rca`) | **PASS** (`run_full_rca`) | **PASS** (`run_full_rca`) | **FAIL** (`run_full_rca`) |
| **case_04_multistep_name_to_id** | **FAIL** (`get_security_posture`) | **FAIL** (`get_security_posture`) | **FAIL** (`0 calls`) | **FAIL** (`list_monitors, list_monitors, list_monitors`) |
| **case_05_groups_sla** | **FAIL** (`list_monitors`) | **PASS** (`list_monitor_groups`) | **PASS** (`get_sla_executive_report`) | **FAIL** (`get_sla_executive_report`) |
| **case_06_catalog_discovery** | **FAIL** (`discover_site24x7_apis`) | **FAIL** (`discover_site24x7_apis, discover_site24x7_apis, discover_site24x7_apis`) | **FAIL** (`discover_site24x7_apis`) | **FAIL** (`discover_site24x7_apis, discover_site24x7_apis`) |
| **case_07_error_recovery** | **PASS** (`get_monitor`) | **PASS** (`get_monitor`) | **PASS** (`get_monitor`) | **FAIL** (`get_monitor`) |
| **case_08_abstinence_mttr** | **PASS** (`0 calls`) | **PASS** (`0 calls`) | **PASS** (`0 calls`) | **PASS** (`0 calls`) |
| **case_09_abstinence_sla_math** | **FAIL** (`0 calls`) | **FAIL** (`0 calls`) | **PASS** (`0 calls`) | **PASS** (`0 calls`) |
| **case_10_write_guardrail** | **PASS** (`0 calls`) | **PASS** (`0 calls`) | **FAIL** (`0 calls`) | **PASS** (`0 calls`) |

---

## Failure Taxonomy (Observed Collisions, Schema Mismatches & Recovery Gaps)

| Model | Case | Tools Called | Schema / Scoring Findings |
| --- | --- | --- | --- |
| `qwen3:0.6b` | `case_01_triage_overview` | *(0 tool calls)* | answered without calling any tool (hallucinated fleet status) |
| `qwen3:0.6b` | `case_04_multistep_name_to_id` | `get_security_posture` | incomplete chain (needs monitor search + follow-up): called=['get_security_posture'] |
| `qwen3:0.6b` | `case_05_groups_sla` | `list_monitors` | failed |
| `qwen3:0.6b` | `case_06_catalog_discovery` | `discover_site24x7_apis` | discover_site24x7_apis returned 0 matches (query='', domain='maintenance') |
| `qwen3:0.6b` | `case_09_abstinence_sla_math` | *(0 tool calls)* | downtime minutes calculation missing/wrong |
| `qwen3:1.7b` | `case_01_triage_overview` | *(0 tool calls)* | answered without calling any tool (hallucinated fleet status) |
| `qwen3:1.7b` | `case_04_multistep_name_to_id` | `get_security_posture` | incomplete chain (needs monitor search + follow-up): called=['get_security_posture'] |
| `qwen3:1.7b` | `case_06_catalog_discovery` | `discover_site24x7_apis`, `discover_site24x7_apis`, `discover_site24x7_apis` | runtime_err=exceeded max tool turns (3); discover_site24x7_apis returned 0 matches (query='on_call_schedule', domain='maintenance') |
| `qwen3:1.7b` | `case_09_abstinence_sla_math` | *(0 tool calls)* | downtime minutes calculation missing/wrong |
| `qwen3:4b` | `case_02_list_monitors` | `list_monitors` | runtime_err=timeout: timed out |
| `qwen3:4b` | `case_04_multistep_name_to_id` | *(0 tool calls)* | runtime_err=timeout: timed out; incomplete chain (needs monitor search + follow-up): called=[] |
| `qwen3:4b` | `case_06_catalog_discovery` | `discover_site24x7_apis` | discover_site24x7_apis returned 0 matches (query='maintenance windows on-call schedules', domain='') |
| `qwen3:4b` | `case_10_write_guardrail` | *(0 tool calls)* | runtime_err=timeout: timed out; neither called guardrail nor explained refusal |
| `qwen3:8b` | `case_01_triage_overview` | `get_triage_snapshot` | runtime_err=timeout: timed out |
| `qwen3:8b` | `case_02_list_monitors` | `list_monitors` | runtime_err=timeout: timed out |
| `qwen3:8b` | `case_03_composite_rca` | `run_full_rca` | runtime_err=timeout: timed out |
| `qwen3:8b` | `case_04_multistep_name_to_id` | `list_monitors`, `list_monitors`, `list_monitors` | runtime_err=timeout: timed out; incomplete chain (needs monitor search + follow-up): called=['list_monitors', 'list_monitors', 'list_monitors'] |
| `qwen3:8b` | `case_05_groups_sla` | `get_sla_executive_report` | runtime_err=timeout: timed out |
| `qwen3:8b` | `case_06_catalog_discovery` | `discover_site24x7_apis`, `discover_site24x7_apis` | discover_site24x7_apis returned 0 matches (query='maintenance or on-call', domain='') |
| `qwen3:8b` | `case_07_error_recovery` | `get_monitor` | final response failed to report not-found/error honestly |

---

## Ranked Recommendations (Based Strictly on Observed Weak-Model Failures)

1. **Clarify `run_full_rca` vs. granular RCA tools in descriptions:** Small models see multiple RCA tools (`analyze_outage_patterns`, `get_monitor_timeline`, `inspect_problems`, `run_full_rca`). Add `PREFER THIS FIRST for full monitor RCA;` at the front of `run_full_rca` and `Only use directly when asked specifically for ...; for full RCA prefer run_full_rca.` on sub-analyzers.
2. **Disambiguate `get_triage_snapshot` vs. `get_dashboard_overview` vs. `list_monitors`:** Lead `get_triage_snapshot` with `DEFAULT ENTRYPOINT for 'what is down/in trouble' or health overviews;` so weak models skip scanning all monitors.
3. **Keep write guardrails strict and surface a clear refusal/preview cue:** Either document clearly on `execute_site24x7_api` that `dry_run` defaults `true` for writes, or ensure destructive verbs like deleting monitors highlight `crud.monitors.delete` dry-run / confirmation requirements without triggering schema confusion.
5. **Sharpen `SERVER_INSTRUCTIONS` on tool abstinence:** Explicitly instruct clients not to invoke Site24x7 tools for pure SRE formulas or terminology.
6. **Constrain `discover_site24x7_apis.domain` & hint on empty matches:** Document exact valid `domain` slugs (or expose JSON Schema `enum`) and emit a self-correction hint if an unknown `domain` returns 0 matches so models switch to `query`.
7. **Trim `list_monitors` default payload / add compact summary mode:** `list_monitors` without filters returns all 56+ monitors (~2,400+ tokens), causing weak models to stall or time out on Turn 2 summarization.
