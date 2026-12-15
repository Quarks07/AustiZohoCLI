---
name: s247-activity
description: Correlate internal Audit Logs, Infrastructure Events, and Azure Activity Logs for change attribution
argument-hint: "<monitor-id> [hours]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- If empty, call `list_monitors` (`limit: 25`) and ask which monitor to investigate.
- First token: `monitor_id` (required).
- Optional integer token: `hours` (`1..=720`), default `24`.
- Immediately call **`analyze_activity_changes`** in **1 single tool call**.

Render crisp Markdown sections:
1. **Attribution Verdict** (`attribution`, `confidence`, `latest_incident_time`, `azure_check_note`, `verdict_summary`)
2. **Correlated Changes & Events** (`Source`, `Timestamp`, `Action`, `Actor`, `Correlated`, `Delta (m)`, `Description`)
3. **Warnings** (surface `warnings` if any optional log endpoint was unavailable).
