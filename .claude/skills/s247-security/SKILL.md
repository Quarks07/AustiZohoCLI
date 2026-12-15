---
name: s247-security
description: Parallel Site24x7 security posture rollup across SSL/FQDN expiry, defacement, RBL, and brand reputation
argument-hint: "[days_to_expiry]"
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Using the connected Site24x7 MCP server, immediately call **`get_security_posture`** in **1 single tool call**:
- Pass `{"days_to_expiry": 30}` (or the threshold integer from `$ARGUMENTS`).

Present `overall_risk_level`, SSL certificate grades & expiry warnings, website defacement findings, RBL blocklist counts, and Google Safe Browsing brand reputation results.
