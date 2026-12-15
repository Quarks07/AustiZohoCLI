---
name: s247-sla
description: Audit SLA compliance for a Site24x7 monitor group and flag monitors below 99.9% uptime
argument-hint: "<group-id> [period]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- First token: `group_id` (required). If empty, call `list_monitor_groups` to display available group IDs.
- Second token (optional): `period`, default `"30d"`.
- Immediately call `get_availability_report` with `group_id`, `period`, `sort_by: "availability"`, `desc: false`.

Render a Markdown SLA compliance table (`Monitor ID`, `Monitor`, `Type`, `Availability %`, `Downtime`, `Outages`, `SLA Status`) where any monitor with `availability_pct < 99.9` is clearly marked **BREACH (<99.9%)** and `>= 99.9` as **PASS**.
