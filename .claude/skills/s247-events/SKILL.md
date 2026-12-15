---
name: s247-events
description: List paginated Site24x7 events and status changes with optional severity or period filters
argument-hint: "[page] [limit] [severity] [period]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call `list_events`:
- Parse `$ARGUMENTS` with defaults `page: 1`, `limit: 25`, `sort_by: "time"`, `desc: true`:
  - First integer token -> `page`; second integer token -> `limit`.
  - Severity tokens (`down`, `critical`, `trouble`, `up`, `maintenance`, or comma-separated) -> `severities`.
  - Period tokens (`1h`, `6h`, `12h`, `24h`, `today`, `yesterday`, `7d`, `30d`) -> `period`.
  - Any `key=value` tokens (`page=...`, `limit=...`, `severity=...`, `period=...`, `monitor=...`) -> map directly.
- Do not ask follow-up questions when `$ARGUMENTS` is empty.

Render a crisp Markdown table (`Timestamp`, `Monitor`, `Severity`, `Event Type`, `Duration`, `Location`, `Reason`) plus `Showing page X of Y (total N events)`.
