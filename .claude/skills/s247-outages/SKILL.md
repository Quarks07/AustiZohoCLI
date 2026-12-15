---
name: s247-outages
description: List Site24x7 outage history across affected monitors or for a specific monitor
argument-hint: "[monitor-id-or-name] [period]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call `get_outages_report`:
- Parse `$ARGUMENTS` with defaults `period: "7d"`, `desc: true`, `page: 1`, `limit: 25`:
  - Period tokens (`1h`, `6h`, `12h`, `24h`, `today`, `yesterday`, `7d`, `30d`) -> `period`.
  - Remaining non-empty text -> `monitor_id` (omit if none provided so affected monitors are aggregated).
- Do not ask follow-up questions.

Render a crisp Markdown table (`Outage ID`, `Monitor`, `Start Time`, `End Time`, `Duration`, `Status`, `Reason`).
