---
name: s247-types
description: Show Site24x7 dashboard health rollup grouped by monitor type
argument-hint: "[sort_by] [desc]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call `get_dashboard_overview`:
- Set `group_by: "type"`.
- Parse `$ARGUMENTS`:
  - First token (if provided): `sort_by` (`name`, `total`, `up`, `down`, `trouble`, `health_pct`, `response_time`), default `"down"`.
  - If `"asc"` appears in `$ARGUMENTS`, set `desc: false`; otherwise default `desc: true`.
- Do not ask follow-up questions.

Render a crisp Markdown table: `Monitor Type`, `Total`, `Up`, `Down`, `Trouble`, `Critical`, `Maintenance`, `Health %`, `Avg RT (ms)`.
