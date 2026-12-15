---
name: s247-performance
description: Fetch Site24x7 performance metrics report (min/avg/max/latest) for a monitor or group
argument-hint: "[group|monitor] <monitor-or-group-id> [period] [attribute]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), parse `$ARGUMENTS`:
- If empty, call `list_monitor_groups` and `list_monitors` to show valid IDs.
- Optional leading keyword `group` or `monitor`: forces whether `target_id` is a group or monitor.
- Next token: `target_id` (required; ID or display name, including 17-digit numeric Site24x7 IDs).
- Optional period token (`1h`, `24h`, `today`, `yesterday`, `7d`, `30d`): default `"24h"`.
- Optional attribute token (e.g. `cpu`, `memory`): omit if default (`response_time`) so the Site24x7 API uses the monitor's default performance chart.
- **Target resolution when `group`/`monitor` prefix is omitted:**
  - If `target_id` starts with `grp_`, pass `group_id: target_id`.
  - If `target_id` starts with `mon-`, pass `monitor_id: target_id`.
  - Otherwise (such as a plain numeric Site24x7 ID like `77012000000004538` or display name), call `list_monitor_groups` first: if `target_id` matches a group ID or display name, pass `group_id: target_id`; otherwise pass `monitor_id: target_id`.
- Immediately call `get_performance_report`.

Render a crisp Markdown table (`Monitor ID`, `Monitor`, `Attribute`, `Period`, `Min`, `Avg`, `Max`, `Latest`, `Samples`).
