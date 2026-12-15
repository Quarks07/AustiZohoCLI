---
name: s247-sla-exec
description: Fetch configured Site24x7 SLA policies and group SLA executive summary
argument-hint: "[group-id] [period]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server, immediately call **`get_sla_executive_report`** in **1 single tool call**:
- Pass `group_id` if provided in `$ARGUMENTS`, and `period` (default `"7d"`).

Present configured SLA policies and per-monitor SLA availability/response-time compliance rows clearly in Markdown.
