---
name: s247-rca
description: Run the master 6-part AIOps Root Cause Analysis orchestrator for a monitor in 1 parallel MCP call
argument-hint: "<monitor-id> [days:30..90] [hours:1..720]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- If empty, call `list_monitors` (`only_issues: true`, `limit: 25`) and ask which monitor to run full RCA on.
- First token: `monitor_id` (required).
- Optional second integer token: `days` (clamped `30..=90`, default `30`).
- Optional third integer token: `activity_hours` (default `24`).
- Immediately call **`run_full_rca`** in **1 single tool call**.

Render an executive AIOps RCA brief with crisp Markdown tables/sections:
1. **Executive Summary & Prioritized Next Actions** (`executive_summary`, numbered `recommended_next_actions`)
2. **1. Dependency Discovery & Blast Radius** (`dependency_impact`)
3. **2. Outage Patterns (30–90d)** (`outage_patterns`: MTTR, MTBF, clusters, flapping, cascading correlations, active Trouble state)
4. **3. Alerting, Thresholds & Missed Alerts** (`alerting_audit`)
5. **4. Activity & Change Attribution** (`activity_attribution`: `INTERNAL_OUR_END` vs `EXTERNAL_END`, including `azure_check_note`)
6. **5. Maintenance Window Audit** (`maintenance_audit`)
7. **6. IT Automation Audit & Safe Dry-Run Remediation** (`automation_audit` + exact dry-run command hint)
8. **Warnings** (surface any deduplicated `warnings`).
