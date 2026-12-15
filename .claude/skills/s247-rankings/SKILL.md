---
name: s247-rankings
description: Fetch Top-N/Bottom-N fleet latency rankings or single-monitor trend and busy-hours segmentation
argument-hint: "[monitor-id | monitor-type] [period]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server, immediately call **`get_performance_rankings`** in **1 single tool call**:
- If `$ARGUMENTS` specifies a monitor ID or name, pass `monitor_id` (and `period` defaulting to `"7d"`).
- Otherwise pass `monitor_type` (default `"URL"`), `period` (default `"24h"`), and `limit: 10`.

Present ranked response time tables or monthly trends and busy-hours peak buckets in Markdown.
