---
name: s247-anomalies
description: Inspect Site24x7 anomaly counts, detected anomaly items, and scoring/alerting settings
argument-hint: "[period]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server, immediately call **`get_anomaly_insights`** in **1 single tool call**:
- Pass `{"period": "7d"}` (or the period specified in `$ARGUMENTS`).

Present likely/confirmed/informational anomaly counts, affected monitors, and anomaly detection settings clearly in Markdown tables.
