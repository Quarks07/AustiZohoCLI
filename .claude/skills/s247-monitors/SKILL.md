---
name: s247-monitors
description: List Site24x7 monitors with optional status, type, group, search, or sort filters
argument-hint: "[status|type|group|search filters]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server (`s247` or `s247-demo`, whichever is active), immediately call `list_monitors`:
- Parse `$ARGUMENTS` intelligently (with defaults `page: 1`, `limit: 25`, `sort_by: "status"`, `desc: false`):
  - Known status words (`up`, `down`, `trouble`, `critical`, `maintenance`, `suspended`, or comma-separated combinations like `down,trouble`) -> `statuses`.
  - Known monitor types (`URL`, `RESTAPI`, `SERVER`, `SSL_CERT`, `DNS`, `PORT`) -> `monitor_type`.
  - Tokens starting with `grp_` -> `group`.
  - Key=value tokens (`status=...`, `type=...`, `group=...`, `search=...`, `sort=...`, `page=...`, `limit=...`, `desc=true|false`) -> map directly.
  - Remaining text -> `search`.
- Do not ask follow-up questions when `$ARGUMENTS` is empty or uses shorthand.

Render a crisp Markdown table (`Monitor ID`, `Name`, `Type`, `Status`, `RT (ms)`, `Duration`, `Groups`, `Target`) and show the page/total count below.
