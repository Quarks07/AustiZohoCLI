---
name: s247-alarms
description: List currently active Down, Critical, and Trouble Site24x7 alarms
argument-hint: ""
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call `list_events` with:
- `only_active_alarms: true`

Render a crisp Markdown table (`Monitor ID`, `Monitor Name`, `Type`, `Severity`, `Duration`, `Location`, `Reason`). If none are active, state clearly that no alarms are currently firing.
