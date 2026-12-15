---
name: s247-groups
description: Show Site24x7 dashboard health rollup grouped by monitor group
argument-hint: "[sort_by] [desc]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call `get_dashboard_overview`:
- Set `group_by: "group"`.
- Parse `$ARGUMENTS`:
  - First token (if provided): `sort_by` (`name`, `total`, `up`, `down`, `trouble`, `health_pct`, `response_time`), default `"down"`.
  - If `"asc"` appears in `$ARGUMENTS`, set `desc: false`; otherwise default `desc: true`.
- Do not ask follow-up questions.

Render a crisp Markdown table: `Group ID`, `Group Name`, `Total`, `Up`, `Down`, `Trouble`, `Critical`, `Maintenance`, `Health %`, `Avg RT (ms)`.
