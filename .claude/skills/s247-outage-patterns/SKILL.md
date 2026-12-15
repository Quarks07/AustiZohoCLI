---
name: s247-outage-patterns
description: Analyze 30-90 day outage patterns (MTTR, MTBF, recurring clusters, flapping, cascading failures)
argument-hint: "<monitor-id> [days] [dep1,dep2]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- If empty, call `list_monitors` (`limit: 25`) and ask which monitor to analyze.
- First token: `monitor_id` (required).
- Optional integer token (`30..=90`): `days`, default `30`.
- Optional comma-separated dependent monitor IDs/names: `dependent_monitor_ids`.
- Immediately call **`analyze_outage_patterns`** in **1 single tool call**.

Render crisp Markdown sections:
1. **Outage KPIs** (`total_outages`, `total_downtime_human`, `mttr_human`, `mtbf_human`, `probable_root_cause`)
2. **Detected Patterns** (recurring hour/weekday clusters, flapping episodes, cascading correlations)
3. **Warnings** (surface `warnings` if any endpoint was unavailable).
