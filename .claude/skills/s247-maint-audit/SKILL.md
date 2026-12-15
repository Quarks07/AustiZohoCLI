---
name: s247-maint-audit
description: Audit Site24x7 maintenance windows, suppressed alerts, and unscheduled recurring outages
argument-hint: "[monitor-id] [days]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- Optional first non-integer token: `monitor_id` (omit for full-account audit).
- Optional integer token: `days`, default `30`.
- Immediately call **`audit_maintenance`** in **1 single tool call**.

Render crisp Markdown tables for:
1. **Window Inventory** (active, upcoming, recurring, and stale/expired windows)
2. **Overlapping / Suppressed Outages** (`suppressed_outages`)
3. **Actionable Recommendations** (`ATTACH_TO_EXISTING`, `MODIFY_WINDOW`, `DELETE_STALE`, `CREATE_NEW`) & any `warnings`.
