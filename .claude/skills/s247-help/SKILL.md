---
name: s247-help
description: Show all 26 Site24x7 zero-UI slash commands and optionally list live monitor group IDs
argument-hint: ""
disable-model-invocation: true
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

Display this complete 26-command Site24x7 zero-UI reference cleanly as Markdown tables, and if the connected Site24x7 MCP server (`s247` or `s247-demo`) is available, also call `list_monitor_groups` to list active group IDs (numeric IDs on live Site24x7 or `grp_*` in `--mock`) for quick copy-paste:

### Dashboards
| Command | Purpose |
| --- | --- |
| `/s247-overview [group]` | Executive KPI summary + failing & slowest monitors |
| `/s247-triage` | One-command NOC triage (overview + unhealthy monitors + latest 5 events) |
| `/s247-noc [group]` | Unhealthy/impacted monitors sorted by urgency |
| `/s247-groups [sort] [desc]` | Dashboard health rollup by monitor group |
| `/s247-types [sort] [desc]` | Dashboard health rollup by monitor type |

### Monitors
| Command | Purpose |
| --- | --- |
| `/s247-monitors [filters]` | Monitors inventory with status/type/group/search/sort filters |
| `/s247-down` | Down, Critical, and Trouble monitors sorted by response time desc |
| `/s247-slow [limit]` | Top slowest monitors by response time desc (default 10) |
| `/s247-monitor <id-or-name>` | Detailed live status, locations, and configuration for one monitor |

### Events
| Command | Purpose |
| --- | --- |
| `/s247-events [page] [limit] [severity] [period]` | Paginated events feed (default `page=1`, `limit=25`) |
| `/s247-alarms` | Currently active Down/Critical/Trouble alarms |
| `/s247-outages [monitor] [period]` | Outage history table (default `7d`) |
| `/s247-timeline <id-or-name>` | Unified incident timeline (detail + events + outages + poll logs) |

### Reports
| Command | Purpose |
| --- | --- |
| `/s247-availability [group\|monitor] <id> [period]` | Availability summary (supports numeric group/monitor IDs, default `7d`) |
| `/s247-sla <group-id> [period]` | SLA compliance audit flagging monitors < 99.9% (default `30d`) |
| `/s247-performance [group\|monitor] <id> [period] [attr]` | Performance report (supports numeric group/monitor IDs, default `24h`) |
| `/s247-summary <monitor-id> [period]` | Combined availability + latency summary (default `24h`) |
| `/s247-logs <monitor-id> [YYYY-MM-DD] [limit]` | Per-location poll check logs (date defaults to today, limit `25`) |

### RCA & Automation
| Command | Purpose |
| --- | --- |
| `/s247-rca <monitor-id> [days] [hours]` | Master 6-part AIOps Root Cause Analysis orchestrator in 1 parallel call |
| `/s247-deps <monitor-id> [auto\|cloud\|k8s\|server\|apm\|network]` | Dependency discovery & live blast radius |
| `/s247-outage-patterns <monitor-id> [days] [dep1,dep2]` | 30-90d outage pattern, flapping, & cascading failure analyzer |
| `/s247-alert-audit [monitor-id] [days]` | Threshold, notification, integration, and missed-alert audit |
| `/s247-activity <monitor-id> [hours]` | Internal Audit vs External Infra/Azure change attribution |
| `/s247-maint-audit [monitor-id] [days]` | Maintenance window, suppression, and recurrence audit |
| `/s247-automation <monitor-id> [audit\|reuse\|create] [id]` | IT Automation audit, KB recs & read-only `preview_it_automation` |
