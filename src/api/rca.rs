use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc};
use serde_json::{Map, Value, json};
use tokio::task::JoinSet;

use crate::api::automation_kb;
use crate::api::endpoints::{Site24x7Service, find_monitor};
use crate::api::models::{
    EventRecord, MonitorRecord, MonitorStatus, OutageRecord, RawMonitorConfig, RawOutageItem,
    ReportPeriod, format_duration_secs,
};
use crate::api::query::{EventFilter, EventSortField, SortOrder};
use crate::api::rca_endpoints::{
    AddmDependencyProvider, PlannedAddmProvider, fetch_alert_logs, fetch_apm_service_map,
    fetch_audit_logs, fetch_azure_activity_logs, fetch_dependency_tree_with_fallback,
    fetch_infra_events, fetch_it_automations, fetch_maintenance_windows, fetch_network_layer2_map,
    fetch_notification_profiles, fetch_outages_with_fallback, fetch_thirdparty_integrations,
    fetch_threshold_profiles, fetch_user_groups,
};
use crate::api::rca_models::{
    ActivityAttributionReport, ActivityChangeEvent, AlertingAuditReport, AlertingGap,
    CascadingCorrelation, ChangeAttribution, DependencyImpactSummary, DependentMonitorStatus,
    FlappingEpisode, FullRcaReport, ItAutomationApplyResult, ItAutomationAuditReport,
    ItAutomationRecord, KbAutomationRecommendation, MaintenanceAction, MaintenanceAuditReport,
    MaintenanceOutageOverlap, MaintenanceRecommendation, MaintenanceWindowSummary,
    MissedAlertRecord, OutagePattern, OutagePatternAnalysis, PlannedWriteRequest, RawAlertLogItem,
    RawAuditLogItem, RawAzureActivityItem, RawInfraEventItem, RawMaintenanceWindow,
    RawNotificationProfile, RawThresholdProfile, RawUserGroup, ThirdPartyFinding,
    ThresholdMisconfig, TimeCluster,
};
use crate::error::AppError;

#[derive(Debug, Clone)]
struct DatedOutage {
    record: OutageRecord,
    start_ts: Option<DateTime<Utc>>,
    end_ts: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
struct ParsedMaintenanceWindow {
    win: RawMaintenanceWindow,
    start_ts: Option<DateTime<Utc>>,
    end_ts: Option<DateTime<Utc>>,
    is_recurring: bool,
    is_broad: bool,
}

impl Site24x7Service {
    /// Subtask 2: Analyzes 30–90 day outage patterns (MTTR, MTBF, recurring hour/weekday
    /// clusters, flapping episodes, and ±5 minute cascading correlations with dependent monitors).
    /// When `dependent_monitor_ids` is empty and `include_dependents` is true (default),
    /// dependent monitors are automatically discovered via `get_dependency_impact`.
    pub async fn analyze_outage_patterns(
        &self,
        monitor_id: &str,
        dependent_monitor_ids: &[String],
        days: Option<u32>,
        include_dependents: Option<bool>,
        refresh: Option<bool>,
    ) -> Result<OutagePatternAnalysis, AppError> {
        let days_clamped = days.unwrap_or(30).clamp(30, 90);
        let period = if days_clamped <= 30 {
            ReportPeriod::Last30Days
        } else {
            ReportPeriod::Custom(25)
        };

        let (monitors, cache_hit, fetched_at) = self
            .load_enriched_monitors_cached(refresh.unwrap_or(false))
            .await?;
        let parent = find_monitor(&monitors, monitor_id)?.clone();

        let mut warnings = Vec::new();
        let mut effective_deps: Vec<String> = dependent_monitor_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        if effective_deps.is_empty() && include_dependents.unwrap_or(true) {
            match self
                .get_dependency_impact(&parent.monitor_id, Some("auto"), Some(false))
                .await
            {
                Ok(impact) => {
                    warnings.extend(impact.warnings);
                    effective_deps = impact
                        .dependent_monitors
                        .into_iter()
                        .map(|d| d.monitor_id)
                        .collect();
                }
                Err(err) => {
                    warnings.push(format!("auto dependency discovery skipped: {err}"));
                }
            }
        }

        let mut dep_monitors: Vec<MonitorRecord> = Vec::new();
        let mut seen_deps: HashSet<String> = HashSet::new();
        seen_deps.insert(parent.monitor_id.clone());

        for trimmed in effective_deps {
            match find_monitor(&monitors, &trimmed) {
                Ok(m) => {
                    if seen_deps.insert(m.monitor_id.clone()) {
                        dep_monitors.push(m.clone());
                    }
                }
                Err(_) => {
                    if seen_deps.insert(trimmed.clone()) {
                        dep_monitors.push(MonitorRecord {
                            monitor_id: trimmed.clone(),
                            name: trimmed,
                            monitor_type: "UNKNOWN".to_string(),
                            status: crate::api::models::MonitorStatus::Unknown(-1),
                            status_code: -1,
                            response_time_ms: None,
                            last_polled: None,
                            duration: None,
                            group_ids: Vec::new(),
                            group_names: Vec::new(),
                            outage_reason: None,
                            target: None,
                        });
                    }
                }
            }
        }

        let client = self.client().clone();
        let endpoints = self.rca_endpoints().clone();
        let parent_id = parent.monitor_id.clone();
        let parent_name = parent.name.clone();

        let parent_fut = async {
            let mut local_warn = Vec::new();
            let raw = fetch_outages_with_fallback(
                &client,
                &endpoints,
                &parent_id,
                period,
                &mut local_warn,
            )
            .await;
            (raw, local_warn)
        };

        let deps_fut = async {
            let mut set = JoinSet::new();
            for dep in &dep_monitors {
                let c = client.clone();
                let ep = endpoints.clone();
                let did = dep.monitor_id.clone();
                let dname = dep.name.clone();
                set.spawn(async move {
                    let mut w = Vec::new();
                    let raw = fetch_outages_with_fallback(&c, &ep, &did, period, &mut w).await;
                    (did, dname, raw, w)
                });
            }
            let mut out = Vec::new();
            while let Some(res) = set.join_next().await {
                if let Ok(item) = res {
                    out.push(item);
                }
            }
            out
        };

        let ((parent_raw, parent_warn), dep_raws) = tokio::join!(parent_fut, deps_fut);
        warnings.extend(parent_warn);

        let mut all_parent = normalize_outages(parent_raw, &parent_id, &parent_name);
        let mut all_deps: Vec<(String, String, Vec<DatedOutage>)> =
            Vec::with_capacity(dep_raws.len());
        for (did, dname, raw_opt, w) in dep_raws {
            warnings.extend(w);
            let list = normalize_outages(raw_opt, &did, &dname);
            all_deps.push((did, dname, list));
        }

        let ref_now = compute_reference_now(
            self.client().is_mock(),
            all_parent.iter().filter_map(|o| o.start_ts).chain(
                all_deps
                    .iter()
                    .flat_map(|(_, _, list)| list.iter().filter_map(|o| o.start_ts)),
            ),
        );
        let cutoff = ref_now - Duration::days(i64::from(days_clamped));

        all_parent.retain(|o| o.start_ts.is_none_or(|ts| ts >= cutoff && ts <= ref_now));
        all_parent.sort_by_key(|a| a.start_ts);

        for (_, _, list) in &mut all_deps {
            list.retain(|o| o.start_ts.is_none_or(|ts| ts >= cutoff && ts <= ref_now));
            list.sort_by_key(|a| a.start_ts);
        }

        let total_outages = all_parent.len();
        let total_downtime_secs: u64 = all_parent.iter().map(|o| o.record.duration_secs).sum();
        let mttr_secs = if total_outages > 0 {
            Some(total_downtime_secs / total_outages as u64)
        } else {
            None
        };
        let mtbf_secs = compute_mtbf_secs(&all_parent);

        let recurring_hour_clusters = compute_hour_clusters(&all_parent);
        let recurring_weekday_clusters = compute_weekday_clusters(&all_parent);
        let flapping_episodes = detect_flapping_episodes(&all_parent);
        let cascading_correlations = detect_cascading_failures(&all_parent, &all_deps);

        let mut patterns = Vec::new();
        for cluster in &recurring_hour_clusters {
            patterns.push(OutagePattern {
                pattern_type: "recurring_hour".to_string(),
                severity: "medium".to_string(),
                summary: format!(
                    "{} outages clustered around {}",
                    cluster.count, cluster.label
                ),
                evidence: cluster.outage_ids.clone(),
            });
        }
        for cluster in &recurring_weekday_clusters {
            patterns.push(OutagePattern {
                pattern_type: "recurring_weekday".to_string(),
                severity: "medium".to_string(),
                summary: format!("{} outages occurred on {}", cluster.count, cluster.label),
                evidence: cluster.outage_ids.clone(),
            });
        }
        for flap in &flapping_episodes {
            patterns.push(OutagePattern {
                pattern_type: "flapping".to_string(),
                severity: "high".to_string(),
                summary: format!(
                    "{} repeated outages within {} minutes ({} .. {})",
                    flap.outage_count, flap.window_mins, flap.start_time, flap.end_time
                ),
                evidence: flap.outage_ids.clone(),
            });
        }
        if !cascading_correlations.is_empty() {
            let mut dep_names: Vec<String> = cascading_correlations
                .iter()
                .map(|c| c.dependent_monitor_name.clone())
                .collect();
            dep_names.sort();
            dep_names.dedup();
            patterns.push(OutagePattern {
                pattern_type: "cascading_failure".to_string(),
                severity: "high".to_string(),
                summary: format!(
                    "{} cascading failure correlation(s) within ±5m across: {}",
                    cascading_correlations.len(),
                    dep_names.join(", ")
                ),
                evidence: cascading_correlations
                    .iter()
                    .map(|c| format!("{}->{}", c.parent_outage_id, c.dependent_outage_id))
                    .collect(),
            });
        }

        let recent_non_up_events = if total_outages == 0 {
            self.list_events(
                &EventFilter {
                    monitor: Some(parent_id.clone()),
                    severities: vec![
                        "Trouble".to_string(),
                        "ConfigurationError".to_string(),
                        "Critical".to_string(),
                        "Down".to_string(),
                    ],
                    ..Default::default()
                },
                EventSortField::Time,
                SortOrder::Desc,
                1,
                10,
                Some(false),
            )
            .await
            .map(|p| p.items)
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        if total_outages == 0 && parent.status.is_issue() {
            let reason = parent
                .outage_reason
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .unwrap_or("active non-Up issue state");
            patterns.push(OutagePattern {
                pattern_type: "active_non_down_state".to_string(),
                severity: if parent.status == MonitorStatus::Critical
                    || parent.status == MonitorStatus::Down
                {
                    "high".to_string()
                } else {
                    "medium".to_string()
                },
                summary: format!(
                    "Zero Down outages in {days_clamped}d, but monitor is currently {} ({reason})",
                    parent.status.label()
                ),
                evidence: vec![parent.monitor_id.clone()],
            });
        } else if total_outages == 0 && !recent_non_up_events.is_empty() {
            patterns.push(OutagePattern {
                pattern_type: "recent_trouble_events".to_string(),
                severity: "medium".to_string(),
                summary: format!(
                    "Zero Down outages in {days_clamped}d, but {} recent Trouble/non-Down event(s) observed",
                    recent_non_up_events.len()
                ),
                evidence: recent_non_up_events
                    .iter()
                    .take(5)
                    .map(|e| e.event_id.clone())
                    .collect(),
            });
        }

        let probable_root_cause = synthesize_outage_root_cause(
            days_clamped,
            &all_parent,
            &recurring_hour_clusters,
            &flapping_episodes,
            &cascading_correlations,
            &parent,
            &recent_non_up_events,
        );

        Ok(OutagePatternAnalysis {
            monitor_id: parent_id,
            monitor_name: parent_name,
            days: days_clamped,
            dependent_monitor_ids: dep_monitors.into_iter().map(|m| m.monitor_id).collect(),
            total_outages,
            total_downtime_secs,
            total_downtime_human: format_duration_secs(total_downtime_secs),
            mttr_secs,
            mttr_human: mttr_secs.map(format_duration_secs),
            mtbf_secs,
            mtbf_human: mtbf_secs.map(format_duration_secs),
            recurring_hour_clusters,
            recurring_weekday_clusters,
            flapping_episodes,
            cascading_correlations,
            patterns,
            probable_root_cause,
            warnings,
            cache_hit,
            fetched_at: fetched_at.to_rfc3339(),
        })
    }

    /// Subtask 3: Audits monitor threshold profiles, notification profiles, user groups,
    /// third-party integrations, and cross-references outages against Alert Logs.
    pub async fn audit_alerting_config(
        &self,
        monitor_id: Option<&str>,
        days: Option<u32>,
        refresh: Option<bool>,
    ) -> Result<AlertingAuditReport, AppError> {
        let days_clamped = days.unwrap_or(30).max(1);
        let force_refresh = refresh.unwrap_or(false);
        let (monitors, cache_hit, fetched_at) =
            self.load_enriched_monitors_cached(force_refresh).await?;

        let scoped_monitors: Vec<MonitorRecord> =
            match monitor_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(target) => vec![find_monitor(&monitors, target)?.clone()],
                None => monitors.clone(),
            };
        let scope_label = match monitor_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(_) => scoped_monitors[0].monitor_id.clone(),
            None => "account".to_string(),
        };
        let single_target_id = if scoped_monitors.len() == 1 {
            Some(scoped_monitors[0].monitor_id.as_str())
        } else {
            None
        };

        let client = self.client().clone();
        let endpoints = self.rca_endpoints().clone();

        let tp_fut = async {
            let mut w = Vec::new();
            let v = fetch_threshold_profiles(&client, &endpoints, &mut w).await;
            (v, w)
        };
        let np_fut = async {
            let mut w = Vec::new();
            let v = fetch_notification_profiles(&client, &endpoints, &mut w).await;
            (v, w)
        };
        let ug_fut = async {
            let mut w = Vec::new();
            let v = fetch_user_groups(&client, &endpoints, &mut w).await;
            (v, w)
        };
        let int_fut = async {
            let mut w = Vec::new();
            let v = fetch_thirdparty_integrations(&client, &endpoints, &mut w).await;
            (v, w)
        };
        let logs_fut = async {
            let mut w = Vec::new();
            let v =
                fetch_alert_logs(&client, &endpoints, days_clamped, single_target_id, &mut w).await;
            (v, w)
        };
        let cfg_fut = client.get_monitors_metadata_cached();
        let single_detail_fut = async {
            if let Some(id) = single_target_id {
                client
                    .get::<RawMonitorConfig>(&format!("/monitors/{id}"))
                    .await
                    .ok()
            } else {
                None
            }
        };
        let outages_fut = self.fetch_outages_batch(&scoped_monitors, days_clamped);

        let (
            (threshold_profiles, w1),
            (notification_profiles, w2),
            (user_groups, w3),
            (integrations, w4),
            ((alert_logs, alert_logs_ok), w5),
            cfg_res,
            single_detail_opt,
            (outages_by_mon, w6),
        ) = tokio::join!(
            tp_fut,
            np_fut,
            ug_fut,
            int_fut,
            logs_fut,
            cfg_fut,
            single_detail_fut,
            outages_fut,
        );

        let mut warnings = Vec::new();
        warnings.extend(w1);
        warnings.extend(w2);
        warnings.extend(w3);
        warnings.extend(w4);
        warnings.extend(w5);
        warnings.extend(w6);

        let mut cfg_by_id: HashMap<String, RawMonitorConfig> = match cfg_res {
            Ok(list) => list
                .into_iter()
                .map(|c| (c.monitor_id.clone(), c))
                .collect(),
            Err(err) => {
                warnings.push(format!("monitors metadata unavailable: {err}"));
                HashMap::new()
            }
        };
        if let Some(detail_cfg) = single_detail_opt {
            cfg_by_id.insert(detail_cfg.monitor_id.clone(), detail_cfg);
        }

        let tp_map: HashMap<&str, &RawThresholdProfile> = threshold_profiles
            .iter()
            .map(|p| (p.profile_id.as_str(), p))
            .collect();
        let np_map: HashMap<&str, &RawNotificationProfile> = notification_profiles
            .iter()
            .map(|p| (p.profile_id.as_str(), p))
            .collect();
        let ug_map: HashMap<&str, &RawUserGroup> = user_groups
            .iter()
            .map(|g| (g.user_group_id.as_str(), g))
            .collect();

        let mut gaps = Vec::new();
        let mut misconfigurations = Vec::new();
        let mut seen_profiles: HashSet<String> = HashSet::new();
        let mut referenced_integrations: HashSet<String> = HashSet::new();

        for np in &notification_profiles {
            for sid in &np.third_party_services {
                referenced_integrations.insert(sid.clone());
            }
            for sid in extract_string_list_from_extra(
                &np.extra,
                &["thirdparty_services", "third_party_integrations"],
            ) {
                referenced_integrations.insert(sid);
            }
        }

        for mon in &scoped_monitors {
            let cfg = cfg_by_id.get(&mon.monitor_id);
            let tp_id = cfg.and_then(|c| {
                extract_opt_str_from_extra(&c.extra, &["threshold_profile_id", "threshold_id"])
            });
            let np_id = cfg.and_then(|c| {
                extract_opt_str_from_extra(
                    &c.extra,
                    &["notification_profile_id", "notification_id"],
                )
            });
            let mut mon_ug_ids = cfg
                .map(|c| {
                    extract_string_list_from_extra(&c.extra, &["user_group_ids", "user_groups"])
                })
                .unwrap_or_default();
            if let Some(c) = cfg {
                for sid in extract_string_list_from_extra(
                    &c.extra,
                    &["third_party_services", "thirdparty_services"],
                ) {
                    referenced_integrations.insert(sid);
                }
            }

            if tp_id.is_none() && !threshold_profiles.is_empty() {
                gaps.push(AlertingGap {
                    monitor_id: mon.monitor_id.clone(),
                    monitor_name: mon.name.clone(),
                    severity: "medium".to_string(),
                    category: "missing_threshold_profile".to_string(),
                    detail: "Monitor has no threshold_profile_id assigned.".to_string(),
                    remediation: "Attach a threshold profile matching this monitor type."
                        .to_string(),
                });
            } else if let Some(ref tid) = tp_id
                && let Some(profile) = tp_map.get(tid.as_str())
                && seen_profiles.insert(format!("{}:{}", mon.monitor_id, tid))
            {
                inspect_threshold_profile(Some(mon), profile, &mut misconfigurations);
            }

            if np_id.is_none() && !notification_profiles.is_empty() {
                gaps.push(AlertingGap {
                    monitor_id: mon.monitor_id.clone(),
                    monitor_name: mon.name.clone(),
                    severity: "high".to_string(),
                    category: "missing_notification_profile".to_string(),
                    detail: "Monitor has no notification_profile_id configured.".to_string(),
                    remediation:
                        "Assign an active notification profile with email/webhook alerting."
                            .to_string(),
                });
            } else if let Some(ref nid) = np_id
                && let Some(np) = np_map.get(nid.as_str())
            {
                if mon_ug_ids.is_empty() {
                    mon_ug_ids.extend(np.user_group_ids.clone());
                }
                if notification_channels_disabled(np) {
                    gaps.push(AlertingGap {
                        monitor_id: mon.monitor_id.clone(),
                        monitor_name: mon.name.clone(),
                        severity: "critical".to_string(),
                        category: "disabled_alert_channels".to_string(),
                        detail: format!(
                            "Notification profile '{}' ({}) has all downtime alert channels disabled.",
                            np.profile_name, np.profile_id
                        ),
                        remediation: "Enable Email/SMS/Voice/Push or down_alert_channels on the notification profile.".to_string(),
                    });
                }
                if np.escalation_enabled == Some(false) || np.persistent_alert == Some(false) {
                    gaps.push(AlertingGap {
                        monitor_id: mon.monitor_id.clone(),
                        monitor_name: mon.name.clone(),
                        severity: "medium".to_string(),
                        category: "disabled_escalation_or_persistent".to_string(),
                        detail: format!(
                            "Notification profile '{}' disables escalation or persistent alerts.",
                            np.profile_name
                        ),
                        remediation:
                            "Enable escalation and persistent alerts for critical services."
                                .to_string(),
                    });
                }
            }

            if !user_groups.is_empty() {
                if mon_ug_ids.is_empty() {
                    gaps.push(AlertingGap {
                        monitor_id: mon.monitor_id.clone(),
                        monitor_name: mon.name.clone(),
                        severity: "high".to_string(),
                        category: "missing_user_group".to_string(),
                        detail: "Monitor has empty user_group_ids and no alert contacts."
                            .to_string(),
                        remediation: "Attach a populated alert User Group (on-call or SRE team)."
                            .to_string(),
                    });
                } else {
                    let has_any_contact = mon_ug_ids.iter().any(|gid| {
                        ug_map
                            .get(gid.as_str())
                            .is_some_and(|ug| !ug.users.is_empty() || !ug.email_ids.is_empty())
                    });
                    if !has_any_contact {
                        gaps.push(AlertingGap {
                            monitor_id: mon.monitor_id.clone(),
                            monitor_name: mon.name.clone(),
                            severity: "critical".to_string(),
                            category: "empty_alert_contacts".to_string(),
                            detail: format!(
                                "Assigned user group(s) [{}] contain zero users or email contacts.",
                                mon_ug_ids.join(", ")
                            ),
                            remediation:
                                "Add active on-call contacts or emails to the assigned User Group."
                                    .to_string(),
                        });
                    }
                }
            }
        }

        // If account-wide audit and some profiles weren't linked to specific monitors, still inspect them.
        if single_target_id.is_none() {
            let linked_tp_ids: HashSet<String> = cfg_by_id
                .values()
                .filter_map(|c| {
                    extract_opt_str_from_extra(&c.extra, &["threshold_profile_id", "threshold_id"])
                })
                .collect();
            for tp in &threshold_profiles {
                if !linked_tp_ids.contains(&tp.profile_id) {
                    inspect_threshold_profile(None, tp, &mut misconfigurations);
                }
            }
        }

        // Third-party integration gaps
        let mut third_party_findings = Vec::new();
        for intg in &integrations {
            let disabled =
                intg.is_enabled == Some(false) || status_value_looks_inactive(&intg.status);
            if disabled {
                third_party_findings.push(ThirdPartyFinding {
                    integration_id: intg.service_id.clone(),
                    name: intg.name.clone(),
                    service_type: intg.service_type.clone(),
                    severity: "high".to_string(),
                    issue: "Third-party integration is inactive or failing.".to_string(),
                    recommendation: "Re-authorize/enable the integration and send a test alert."
                        .to_string(),
                });
            }

            let mapped_on_intg =
                !intg.mapped_monitors.is_empty() || !intg.mapped_notification_profiles.is_empty();
            let mapped_on_profiles = referenced_integrations.contains(&intg.service_id);
            if !mapped_on_intg && !mapped_on_profiles {
                third_party_findings.push(ThirdPartyFinding {
                    integration_id: intg.service_id.clone(),
                    name: intg.name.clone(),
                    service_type: intg.service_type.clone(),
                    severity: "medium".to_string(),
                    issue: "Third-party integration is not mapped to any monitor or notification profile.".to_string(),
                    recommendation: "Link this integration in Notification Profiles or Third-Party settings.".to_string(),
                });
            }
        }

        // Cross-reference outages vs Alert Logs
        let mut missed_alerts = Vec::new();
        if alert_logs_ok {
            for mon in &scoped_monitors {
                if let Some(list) = outages_by_mon.get(&mon.monitor_id) {
                    for outage in list {
                        if !has_matching_alert_log(&mon.monitor_id, outage, &alert_logs) {
                            missed_alerts.push(MissedAlertRecord {
                                monitor_id: mon.monitor_id.clone(),
                                monitor_name: mon.name.clone(),
                                outage_id: outage.record.outage_id.clone(),
                                outage_start_time: outage.record.start_time.clone(),
                                reason:
                                    "Outage occurred with no matching alert entry in Alert Logs."
                                        .to_string(),
                            });
                        }
                    }
                }
            }
        }

        let mut critical_count = 0usize;
        let mut high_count = missed_alerts.len();
        let mut medium_count = 0usize;
        let mut low_count = 0usize;

        for sev in gaps
            .iter()
            .map(|g| g.severity.as_str())
            .chain(misconfigurations.iter().map(|m| m.severity.as_str()))
            .chain(third_party_findings.iter().map(|t| t.severity.as_str()))
        {
            match sev {
                "critical" => critical_count += 1,
                "high" => high_count += 1,
                "medium" => medium_count += 1,
                _ => low_count += 1,
            }
        }

        let summary = format!(
            "Audited {} monitor(s): {} critical, {} high, {} medium finding(s) ({} config gaps, {} threshold misconfigs, {} third-party findings, {} missed alerts).",
            scoped_monitors.len(),
            critical_count,
            high_count,
            medium_count,
            gaps.len(),
            misconfigurations.len(),
            third_party_findings.len(),
            missed_alerts.len()
        );

        Ok(AlertingAuditReport {
            scope: scope_label,
            monitors_audited: scoped_monitors.len(),
            critical_count,
            high_count,
            medium_count,
            low_count,
            gaps,
            misconfigurations,
            third_party_findings,
            missed_alerts,
            summary,
            warnings,
            cache_hit,
            fetched_at: fetched_at.to_rfc3339(),
        })
    }

    /// Subtask 5: Audits active, upcoming, recurring, and stale maintenance windows against
    /// outage history and alert logs, producing actionable recommendations.
    pub async fn audit_maintenance(
        &self,
        monitor_id: Option<&str>,
        days: Option<u32>,
        refresh: Option<bool>,
    ) -> Result<MaintenanceAuditReport, AppError> {
        let days_clamped = days.unwrap_or(30).max(1);
        let force_refresh = refresh.unwrap_or(false);
        let (monitors, cache_hit, fetched_at) =
            self.load_enriched_monitors_cached(force_refresh).await?;

        let scoped_monitors: Vec<MonitorRecord> =
            match monitor_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(target) => vec![find_monitor(&monitors, target)?.clone()],
                None => monitors.clone(),
            };
        let scope_label = match monitor_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(_) => scoped_monitors[0].monitor_id.clone(),
            None => "account".to_string(),
        };
        let single_target_id = if scoped_monitors.len() == 1 {
            Some(scoped_monitors[0].monitor_id.as_str())
        } else {
            None
        };

        let client = self.client().clone();
        let endpoints = self.rca_endpoints().clone();

        let maint_fut = async {
            let mut w = Vec::new();
            let v = fetch_maintenance_windows(&client, &endpoints, &mut w).await;
            (v, w)
        };
        let logs_fut = async {
            let mut w = Vec::new();
            let v =
                fetch_alert_logs(&client, &endpoints, days_clamped, single_target_id, &mut w).await;
            (v, w)
        };
        let outages_fut = self.fetch_outages_batch(&scoped_monitors, days_clamped);

        let ((raw_windows, w1), ((alert_logs, alert_logs_ok), w2), (outages_by_mon, w3)) =
            tokio::join!(maint_fut, logs_fut, outages_fut);

        let mut warnings = Vec::new();
        warnings.extend(w1);
        warnings.extend(w2);
        warnings.extend(w3);

        let ref_now = compute_reference_now(
            self.client().is_mock(),
            outages_by_mon
                .values()
                .flat_map(|list| list.iter().filter_map(|o| o.start_ts)),
        );

        let mut active_windows = Vec::new();
        let mut upcoming_windows = Vec::new();
        let mut recurring_windows = Vec::new();
        let mut stale_expired_windows = Vec::new();
        let mut recommendations = Vec::new();

        let stale_cutoff = ref_now - Duration::days(7);

        // Classify windows
        let mut parsed_windows: Vec<ParsedMaintenanceWindow> = Vec::new();

        for win in raw_windows {
            if let Some(tid) = single_target_id
                && !window_covers_monitor(&win, tid, &monitors)
            {
                continue;
            }
            let start_str = combine_date_time(win.start_date.as_deref(), win.start_time.as_deref());
            let end_str = combine_date_time(win.end_date.as_deref(), win.end_time.as_deref());
            let start_ts = start_str.as_deref().and_then(parse_timestamp_utc);
            let end_ts = end_str.as_deref().and_then(parse_timestamp_utc);
            let mtype = win
                .maintenance_type
                .clone()
                .unwrap_or_else(|| "once".to_string());
            let is_recurring = is_recurring_type(&mtype);
            let is_broad = win
                .selection_type
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("all"))
                || (win.monitors.is_empty() && win.monitor_groups.is_empty())
                || win.monitors.len() > 5;

            let status_txt = value_to_label(&win.status).to_ascii_lowercase();
            let state = if status_txt.contains("active") || status_txt == "ongoing" {
                "active"
            } else if status_txt.contains("expired") || status_txt.contains("completed") {
                "expired"
            } else if is_recurring {
                "recurring"
            } else if let (Some(st), Some(et)) = (start_ts, end_ts) {
                if st <= ref_now && ref_now <= et {
                    "active"
                } else if st > ref_now {
                    "upcoming"
                } else if et < stale_cutoff {
                    "stale"
                } else {
                    "expired"
                }
            } else if let Some(st) = start_ts {
                if st > ref_now { "upcoming" } else { "stale" }
            } else {
                "active"
            };

            let summary = MaintenanceWindowSummary {
                maintenance_id: win.maintenance_id.clone(),
                display_name: win.display_name.clone(),
                maintenance_type: mtype,
                state: state.to_string(),
                start_time: start_str,
                end_time: end_str,
                suppress_alerts: win.suppress_alerts.unwrap_or(true),
                target_monitors: win.monitors.clone(),
                selection_type: win.selection_type.clone(),
            };

            match state {
                "active" => active_windows.push(summary),
                "upcoming" => upcoming_windows.push(summary),
                "recurring" => recurring_windows.push(summary),
                _ => {
                    stale_expired_windows.push(summary);
                    recommendations.push(MaintenanceRecommendation {
                        action: MaintenanceAction::DeleteStale,
                        target_monitor_id: single_target_id.map(ToOwned::to_owned),
                        maintenance_id: Some(win.maintenance_id.clone()),
                        rationale: format!(
                            "One-time maintenance window '{}' has expired/gone stale.",
                            win.display_name
                        ),
                        suggested_window: None,
                    });
                }
            }

            parsed_windows.push(ParsedMaintenanceWindow {
                win,
                start_ts,
                end_ts,
                is_recurring,
                is_broad,
            });
        }

        // Check outage overlaps & suppressed alerts
        let mut suppressed_outages = Vec::new();
        let mut unscheduled_by_mon_hour: BTreeMap<(String, String, u32), Vec<String>> =
            BTreeMap::new();
        let mut broad_flagged: HashSet<String> = HashSet::new();

        for mon in &scoped_monitors {
            let Some(list) = outages_by_mon.get(&mon.monitor_id) else {
                continue;
            };
            for outage in list {
                let mut matched_window = false;
                for pw in &parsed_windows {
                    if !window_covers_monitor(&pw.win, &mon.monitor_id, &monitors) {
                        continue;
                    }
                    if outage_overlaps_window(
                        outage,
                        &pw.win,
                        pw.start_ts,
                        pw.end_ts,
                        pw.is_recurring,
                    ) {
                        matched_window = true;
                        let suppress_flag = pw.win.suppress_alerts.unwrap_or(true);
                        let alert_suppressed = suppress_flag
                            && (!alert_logs_ok
                                || !has_matching_alert_log(&mon.monitor_id, outage, &alert_logs));

                        if alert_suppressed || pw.is_broad {
                            suppressed_outages.push(MaintenanceOutageOverlap {
                                monitor_id: mon.monitor_id.clone(),
                                monitor_name: mon.name.clone(),
                                outage_id: outage.record.outage_id.clone(),
                                outage_start_time: outage.record.start_time.clone(),
                                maintenance_id: pw.win.maintenance_id.clone(),
                                maintenance_name: pw.win.display_name.clone(),
                                alert_suppressed,
                                broad_window_risk: pw.is_broad,
                            });
                        }

                        if pw.is_broad && broad_flagged.insert(pw.win.maintenance_id.clone()) {
                            recommendations.push(MaintenanceRecommendation {
                                action: MaintenanceAction::ModifyWindow,
                                target_monitor_id: Some(mon.monitor_id.clone()),
                                maintenance_id: Some(pw.win.maintenance_id.clone()),
                                rationale: format!(
                                    "Maintenance window '{}' is overly broad and overlaps outage(s) such as '{}' on {}. Restrict selection_type to specific monitors/groups.",
                                    pw.win.display_name, outage.record.outage_id, mon.name
                                ),
                                suggested_window: Some(
                                    "Scope to target monitor_groups instead of all monitors".to_string(),
                                ),
                            });
                        }
                    }
                }

                if !matched_window && let Some(ts) = outage.start_ts {
                    unscheduled_by_mon_hour
                        .entry((mon.monitor_id.clone(), mon.name.clone(), ts.hour()))
                        .or_default()
                        .push(outage.record.outage_id.clone());
                }
            }
        }

        let mut unscheduled_recurring_outages = 0usize;
        for ((mid, mname, hour), outage_ids) in unscheduled_by_mon_hour {
            if outage_ids.len() < 2 {
                continue;
            }
            unscheduled_recurring_outages += outage_ids.len();

            // Check if any recurring window matches within +-1h on another monitor
            let existing_match = parsed_windows.iter().find(|pw| {
                pw.is_recurring
                    && !window_covers_monitor(&pw.win, &mid, &monitors)
                    && window_hour_utc(&pw.win, pw.start_ts)
                        .is_some_and(|wh| (wh as i32 - hour as i32).abs() <= 1)
            });

            if let Some(pw) = existing_match {
                let win = &pw.win;
                recommendations.push(MaintenanceRecommendation {
                    action: MaintenanceAction::AttachToExisting,
                    target_monitor_id: Some(mid),
                    maintenance_id: Some(win.maintenance_id.clone()),
                    rationale: format!(
                        "{} recurring unscheduled outages on {} around {:02}:00 UTC match existing recurring window '{}'.",
                        outage_ids.len(),
                        mname,
                        hour,
                        win.display_name
                    ),
                    suggested_window: None,
                });
            } else {
                let end_hour = (hour + 1) % 24;
                recommendations.push(MaintenanceRecommendation {
                    action: MaintenanceAction::CreateNew,
                    target_monitor_id: Some(mid),
                    maintenance_id: None,
                    rationale: format!(
                        "{} recurring unscheduled outages on {} cluster around {:02}:00 UTC with no maintenance window.",
                        outage_ids.len(),
                        mname,
                        hour
                    ),
                    suggested_window: Some(format!(
                        "Recurring daily/weekly {:02}:00-{:02}:00 UTC",
                        hour, end_hour
                    )),
                });
            }
        }

        let summary = format!(
            "Maintenance audit ({days_clamped}d): {} active, {} upcoming, {} recurring, {} stale/expired window(s); {} overlap/suppression event(s), {} recommendation(s).",
            active_windows.len(),
            upcoming_windows.len(),
            recurring_windows.len(),
            stale_expired_windows.len(),
            suppressed_outages.len(),
            recommendations.len()
        );

        Ok(MaintenanceAuditReport {
            scope: scope_label,
            days: days_clamped,
            active_windows,
            upcoming_windows,
            recurring_windows,
            stale_expired_windows,
            suppressed_outages,
            unscheduled_recurring_outages,
            recommendations,
            summary,
            warnings,
            cache_hit,
            fetched_at: fetched_at.to_rfc3339(),
        })
    }

    async fn fetch_outages_batch(
        &self,
        monitors: &[MonitorRecord],
        days: u32,
    ) -> (HashMap<String, Vec<DatedOutage>>, Vec<String>) {
        let period = if days <= 30 {
            ReportPeriod::Last30Days
        } else {
            ReportPeriod::Custom(25)
        };
        let target_list: Vec<MonitorRecord> = if monitors.len() <= 12 {
            monitors.to_vec()
        } else {
            let mut priority: Vec<MonitorRecord> = monitors
                .iter()
                .filter(|m| m.status.is_issue())
                .cloned()
                .collect();
            for m in monitors {
                if priority.len() >= 12 {
                    break;
                }
                if !priority.iter().any(|p| p.monitor_id == m.monitor_id) {
                    priority.push(m.clone());
                }
            }
            priority
        };

        let client = self.client().clone();
        let endpoints = self.rca_endpoints().clone();
        let mut set = JoinSet::new();
        for mon in target_list {
            let c = client.clone();
            let ep = endpoints.clone();
            let mid = mon.monitor_id.clone();
            let mname = mon.name.clone();
            set.spawn(async move {
                let mut w = Vec::new();
                let raw = fetch_outages_with_fallback(&c, &ep, &mid, period, &mut w).await;
                let dated = normalize_outages(raw, &mid, &mname);
                (mid, dated, w)
            });
        }

        let mut map = HashMap::new();
        let mut warnings = Vec::new();
        while let Some(res) = set.join_next().await {
            if let Ok((mid, dated, w)) = res {
                warnings.extend(w);
                map.insert(mid, dated);
            }
        }
        (map, warnings)
    }

    /// Subtask 1: Discovers upstream/downstream monitor dependencies across Cloud/K8s/Server
    /// (`dependency_tree`), APM (`service_maps`), and Network (`layer2_map`), and cross-joins
    /// with live cached `/current_status` to compute blast radius.
    pub async fn get_dependency_impact(
        &self,
        monitor_id: &str,
        source: Option<&str>,
        refresh: Option<bool>,
    ) -> Result<DependencyImpactSummary, AppError> {
        let source_req = source
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("auto")
            .to_ascii_lowercase();

        if !matches!(
            source_req.as_str(),
            "auto" | "cloud" | "k8s" | "server" | "apm" | "network"
        ) {
            return Err(AppError::InvalidArgument(format!(
                "Invalid dependency source '{source_req}'. Expected one of: auto, cloud, k8s, server, apm, network."
            )));
        }

        let (monitors, cache_hit, fetched_at) = self
            .load_enriched_monitors_cached(refresh.unwrap_or(false))
            .await?;
        let root_monitor = find_monitor(&monitors, monitor_id)?.clone();

        let route_mode = if source_req == "auto" {
            auto_route_dependency_source(&root_monitor.monitor_type)
        } else {
            match source_req.as_str() {
                "apm" => "apm",
                "network" => "network",
                _ => "cloud",
            }
        };

        let client = self.client().clone();
        let endpoints = self.rca_endpoints().clone();
        let mon_id = root_monitor.monitor_id.clone();

        let topo_fut = async {
            let mut local_w = Vec::new();
            let mut local_sources = Vec::new();
            let mut local_extracted = Vec::new();
            match route_mode {
                "monitor_config" => {
                    // Web-only monitor types (URL, HOMEPAGE, DNS, SSL_CERT, RESTAPI, PORT, PING, BGP, etc.)
                    // do not support Cloud/K8s /dependency_tree/{id}; resolve monitor_config directly.
                }
                "apm" => {
                    if let Some(val) =
                        fetch_apm_service_map(&client, &endpoints, &mon_id, &mut local_w).await
                    {
                        local_sources.push("apm_service_maps".to_string());
                        extract_dependency_refs(
                            &val,
                            &mon_id,
                            "apm_service_maps",
                            &mut local_extracted,
                        );
                    }
                }
                "network" => {
                    if let Some(val) =
                        fetch_network_layer2_map(&client, &endpoints, &mon_id, &mut local_w).await
                    {
                        local_sources.push("network_layer2_map".to_string());
                        extract_dependency_refs(
                            &val,
                            &mon_id,
                            "network_layer2_map",
                            &mut local_extracted,
                        );
                    }
                }
                _ => {
                    if let Some(val) = fetch_dependency_tree_with_fallback(
                        &client,
                        &endpoints,
                        &mon_id,
                        &mut local_w,
                    )
                    .await
                    {
                        local_sources.push("dependency_tree".to_string());
                        extract_dependency_refs(
                            &val,
                            &mon_id,
                            "dependency_tree",
                            &mut local_extracted,
                        );
                    }
                }
            }
            (local_w, local_sources, local_extracted)
        };
        let detail_path = format!("/monitors/{mon_id}");
        let detail_fut = client.get::<RawMonitorConfig>(&detail_path);
        let cached_cfg_fut = client.get_monitors_metadata_shared();

        let ((warnings, mut source_used, mut extracted), detail_res, cached_cfg_res) =
            tokio::join!(topo_fut, detail_fut, cached_cfg_fut);

        // Merge monitor-level `dependency_resource_ids` from /monitors/{id} and cached /monitors
        let mut config_dep_ids: Vec<String> = Vec::new();
        if let Ok(detail_cfg) = detail_res {
            for dep in detail_cfg.dependency_resource_ids {
                let t = dep.trim().to_string();
                if !t.is_empty() && t != root_monitor.monitor_id && !config_dep_ids.contains(&t) {
                    config_dep_ids.push(t);
                }
            }
        }
        if let Ok(list_cfgs) = cached_cfg_res
            && let Some(matched) = list_cfgs.iter().find(|c| c.monitor_id == mon_id)
        {
            for dep in &matched.dependency_resource_ids {
                let t = dep.trim().to_string();
                if !t.is_empty() && t != root_monitor.monitor_id && !config_dep_ids.contains(&t) {
                    config_dep_ids.push(t);
                }
            }
        }
        if !config_dep_ids.is_empty() || route_mode == "monitor_config" {
            if !source_used.iter().any(|s| s == "monitor_config") {
                source_used.push("monitor_config".to_string());
            }
            for dep_id in config_dep_ids {
                extracted.push((dep_id, "dependency".to_string(), "monitor_config"));
            }
        }

        let addm = PlannedAddmProvider;
        let addm_status = addm.summary_note().to_string();

        let monitor_by_id: HashMap<&str, &MonitorRecord> = monitors
            .iter()
            .map(|m| (m.monitor_id.as_str(), m))
            .collect();

        let mut seen: HashSet<String> = HashSet::new();
        seen.insert(root_monitor.monitor_id.clone());

        let mut dependent_monitors = Vec::new();
        for (dep_id, relation, dep_source) in extracted {
            if !seen.insert(dep_id.clone()) {
                continue;
            }
            if let Some(live) = monitor_by_id.get(dep_id.as_str()) {
                dependent_monitors.push(DependentMonitorStatus {
                    monitor_id: live.monitor_id.clone(),
                    monitor_name: live.name.clone(),
                    monitor_type: live.monitor_type.clone(),
                    status: live.status,
                    status_code: live.status_code,
                    response_time_ms: live.response_time_ms,
                    relation,
                    source: dep_source.to_string(),
                });
            } else {
                dependent_monitors.push(DependentMonitorStatus {
                    monitor_id: dep_id.clone(),
                    monitor_name: dep_id,
                    monitor_type: "UNKNOWN".to_string(),
                    status: MonitorStatus::Unknown(-1),
                    status_code: -1,
                    response_time_ms: None,
                    relation,
                    source: dep_source.to_string(),
                });
            }
        }

        let affected_monitors: Vec<DependentMonitorStatus> = dependent_monitors
            .iter()
            .filter(|d| d.status.is_issue())
            .cloned()
            .collect();

        let blast_radius_count = dependent_monitors.len();
        let affected_count = affected_monitors.len();
        let summary = format!(
            "Dependency impact for {} ({}): {} dependent monitor(s) discovered ({} currently unhealthy) via {}; ADDM: {}.",
            root_monitor.name,
            root_monitor.monitor_id,
            blast_radius_count,
            affected_count,
            if source_used.is_empty() {
                route_mode.to_string()
            } else {
                source_used.join(", ")
            },
            addm_status
        );

        Ok(DependencyImpactSummary {
            root_monitor,
            source_requested: source_req,
            source_used,
            dependent_monitors,
            affected_monitors,
            blast_radius_count,
            affected_count,
            summary,
            addm_status,
            warnings,
            cache_hit,
            fetched_at: fetched_at.to_rfc3339(),
        })
    }

    /// Subtask 4: Correlates Site24x7 Audit Logs (internal changes), Infrastructure Events
    /// (all monitors), and Azure Activity Logs (strictly Azure monitors only) against the
    /// monitor's latest outage/status-change timestamp.
    pub async fn analyze_activity_changes(
        &self,
        monitor_id: &str,
        hours: Option<u32>,
        refresh: Option<bool>,
    ) -> Result<ActivityAttributionReport, AppError> {
        let hours_clamped = hours.unwrap_or(24).clamp(1, 720);
        let (monitors, cache_hit, fetched_at) = self
            .load_enriched_monitors_cached(refresh.unwrap_or(false))
            .await?;
        let target = find_monitor(&monitors, monitor_id)?.clone();

        let client = self.client().clone();
        let endpoints = self.rca_endpoints().clone();
        let mon_id = target.monitor_id.clone();

        let detail_path = format!("/monitors/{mon_id}");
        let detail_fut = client.get::<RawMonitorConfig>(&detail_path);
        let cached_cfg_fut = client.get_monitors_metadata_shared();
        let outages_fut = async {
            let mut w = Vec::new();
            let raw = fetch_outages_with_fallback(
                &client,
                &endpoints,
                &mon_id,
                ReportPeriod::Last30Days,
                &mut w,
            )
            .await;
            (raw, w)
        };
        let audit_fut = async {
            let mut w = Vec::new();
            let items =
                fetch_audit_logs(&client, &endpoints, hours_clamped, Some(&mon_id), &mut w).await;
            (items, w)
        };
        let infra_fut = async {
            let mut w = Vec::new();
            let items =
                fetch_infra_events(&client, &endpoints, hours_clamped, &mon_id, &mut w).await;
            (items, w)
        };

        let (
            detail_res,
            cached_cfg_res,
            (outages_raw, w_out),
            (raw_audits, w_audit),
            (raw_infra, w_infra),
        ) = tokio::join!(
            detail_fut,
            cached_cfg_fut,
            outages_fut,
            audit_fut,
            infra_fut
        );

        let mut warnings = Vec::new();
        warnings.extend(w_out);
        warnings.extend(w_audit);
        warnings.extend(w_infra);

        let list_cfg: Option<RawMonitorConfig> = cached_cfg_res
            .ok()
            .and_then(|list| list.iter().find(|c| c.monitor_id == mon_id).cloned());
        let cfg_opt: Option<RawMonitorConfig> = detail_res.ok().or_else(|| list_cfg.clone());

        // Strictly conditional Azure Activity Logs fetch: ONLY for Azure monitors!
        let is_azure = is_azure_monitor(&target, cfg_opt.as_ref())
            || is_azure_monitor(&target, list_cfg.as_ref());
        let (azure_logs_checked, azure_check_note, raw_azure) = if is_azure {
            let mut w_az = Vec::new();
            let items =
                fetch_azure_activity_logs(&client, &endpoints, hours_clamped, &mon_id, &mut w_az)
                    .await;
            warnings.extend(w_az);
            (
                true,
                "Checked Azure Activity Logs (Azure monitor detected)".to_string(),
                items,
            )
        } else {
            (false, "Skipped: non-Azure monitor".to_string(), Vec::new())
        };

        let outages = normalize_outages(outages_raw, &target.monitor_id, &target.name);
        let latest_outage_ts = outages.iter().filter_map(|o| o.start_ts).max();
        let last_polled_ts = target.last_polled.as_deref().and_then(parse_timestamp_utc);
        let anchor_ts = latest_outage_ts.or(last_polled_ts);
        let latest_incident_time = latest_outage_ts
            .map(|t| t.to_rfc3339())
            .or_else(|| last_polled_ts.map(|t| t.to_rfc3339()));

        let ref_now = compute_reference_now(
            self.client().is_mock(),
            anchor_ts.into_iter().chain(
                raw_audits
                    .iter()
                    .filter_map(|a| parse_timestamp_utc(&a.timestamp))
                    .chain(
                        raw_infra
                            .iter()
                            .filter_map(|e| parse_timestamp_utc(&e.timestamp)),
                    )
                    .chain(
                        raw_azure
                            .iter()
                            .filter_map(|a| parse_timestamp_utc(&a.timestamp)),
                    ),
            ),
        );
        let window_end = anchor_ts.map_or(ref_now, |a| a + Duration::minutes(60));
        let window_start = anchor_ts.unwrap_or(ref_now) - Duration::hours(i64::from(hours_clamped));

        let mut related_ids = collect_monitor_profile_ids(cfg_opt.as_ref());
        related_ids.extend(collect_monitor_profile_ids(list_cfg.as_ref()));
        let internal_changes = normalize_audit_events(
            raw_audits,
            &target,
            &related_ids,
            anchor_ts,
            window_start,
            window_end,
        );
        let external_events =
            normalize_infra_events(raw_infra, &target, anchor_ts, window_start, window_end);
        let azure_activity_events =
            normalize_azure_events(raw_azure, &target, anchor_ts, window_start, window_end);

        let has_internal = internal_changes.iter().any(|e| e.correlated);
        let has_external = external_events.iter().any(|e| e.correlated)
            || azure_activity_events.iter().any(|e| e.correlated);

        let attribution = match (has_internal, has_external) {
            (true, true) => ChangeAttribution::BothInternalAndExternal,
            (true, false) => ChangeAttribution::InternalOurEnd,
            (false, true) => ChangeAttribution::ExternalEnd,
            (false, false) => ChangeAttribution::NoCorrelatedChange,
        };

        let min_correlated_abs_mins = internal_changes
            .iter()
            .chain(&external_events)
            .chain(&azure_activity_events)
            .filter(|e| e.correlated)
            .filter_map(|e| e.delta_from_incident_mins.map(i64::abs))
            .min();

        let confidence = match min_correlated_abs_mins {
            Some(m) if m <= 15 => "high".to_string(),
            Some(m) if m <= 60 => "medium".to_string(),
            _ => "low".to_string(),
        };

        let verdict_summary = build_attribution_verdict(
            &target,
            attribution,
            &confidence,
            internal_changes.iter().filter(|e| e.correlated).count(),
            external_events.iter().filter(|e| e.correlated).count()
                + azure_activity_events
                    .iter()
                    .filter(|e| e.correlated)
                    .count(),
            azure_logs_checked,
        );

        Ok(ActivityAttributionReport {
            monitor_id: target.monitor_id,
            monitor_name: target.name,
            monitor_type: target.monitor_type,
            hours: hours_clamped,
            latest_incident_time,
            attribution,
            confidence,
            azure_logs_checked,
            azure_check_note,
            internal_changes,
            external_events,
            azure_activity_events,
            verdict_summary,
            warnings,
            cache_hit,
            fetched_at: fetched_at.to_rfc3339(),
        })
    }
}

// ---------------------------------------------------------------------------
// Deterministic Analysis Helpers
// ---------------------------------------------------------------------------

fn normalize_outages(
    raw_opt: Option<crate::api::models::RawOutageReportData>,
    default_id: &str,
    default_name: &str,
) -> Vec<DatedOutage> {
    let Some(raw) = raw_opt else {
        return Vec::new();
    };
    let def_id = raw.monitor_id.unwrap_or_else(|| default_id.to_string());
    let def_name = raw.monitor_name.unwrap_or_else(|| default_name.to_string());

    raw.outages
        .into_iter()
        .map(|o| raw_outage_to_dated(o, &def_id, &def_name))
        .collect()
}

fn raw_outage_to_dated(o: RawOutageItem, default_id: &str, default_name: &str) -> DatedOutage {
    let duration_secs = o.duration_secs.unwrap_or(0);
    let duration_human = o
        .duration
        .clone()
        .unwrap_or_else(|| format_duration_secs(duration_secs));
    let status = o.status.unwrap_or_else(|| {
        if o.end_time.is_none() {
            "Ongoing".to_string()
        } else {
            "Resolved".to_string()
        }
    });
    let start_ts = parse_timestamp_utc(&o.start_time);
    let end_ts = o
        .end_time
        .as_deref()
        .and_then(parse_timestamp_utc)
        .or_else(|| start_ts.map(|s| s + Duration::seconds(duration_secs as i64)));

    DatedOutage {
        record: OutageRecord {
            outage_id: o.outage_id,
            monitor_id: o.monitor_id.unwrap_or_else(|| default_id.to_string()),
            monitor_name: o.monitor_name.unwrap_or_else(|| default_name.to_string()),
            start_time: o.start_time,
            end_time: o.end_time,
            duration_secs,
            duration_human,
            reason: o.reason,
            status,
        },
        start_ts,
        end_ts,
    }
}

fn compute_reference_now(
    is_mock: bool,
    timestamps: impl Iterator<Item = DateTime<Utc>>,
) -> DateTime<Utc> {
    let now = Utc::now();
    if is_mock {
        timestamps.max().map_or(now, |latest| latest.max(now))
    } else {
        now
    }
}

fn parse_timestamp_utc(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(DateTime::from_naive_utc_and_offset(ndt, Utc));
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        && let Some(ndt) = d.and_hms_opt(0, 0, 0)
    {
        return Some(DateTime::from_naive_utc_and_offset(ndt, Utc));
    }
    None
}

fn compute_mtbf_secs(sorted_outages: &[DatedOutage]) -> Option<u64> {
    if sorted_outages.len() < 2 {
        return None;
    }
    let mut gaps = Vec::new();
    for pair in sorted_outages.windows(2) {
        if let (Some(prev_start), Some(next_start)) = (pair[0].start_ts, pair[1].start_ts) {
            let prev_end = pair[0].end_ts.unwrap_or(prev_start);
            let gap = (next_start - prev_end).num_seconds().max(0) as u64;
            gaps.push(gap);
        }
    }
    if gaps.is_empty() {
        None
    } else {
        Some(gaps.iter().sum::<u64>() / gaps.len() as u64)
    }
}

fn compute_hour_clusters(outages: &[DatedOutage]) -> Vec<TimeCluster> {
    let mut by_hour: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for o in outages {
        if let Some(ts) = o.start_ts {
            by_hour
                .entry(ts.hour())
                .or_default()
                .push(o.record.outage_id.clone());
        }
    }
    let mut out: Vec<TimeCluster> = by_hour
        .into_iter()
        .filter(|(_, ids)| ids.len() >= 2)
        .map(|(h, ids)| TimeCluster {
            label: format!("{h:02}:00 UTC"),
            count: ids.len(),
            outage_ids: ids,
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
    out
}

fn compute_weekday_clusters(outages: &[DatedOutage]) -> Vec<TimeCluster> {
    let mut by_day: BTreeMap<u32, (String, Vec<String>)> = BTreeMap::new();
    for o in outages {
        if let Some(ts) = o.start_ts {
            let wd = ts.weekday();
            let entry = by_day
                .entry(wd.num_days_from_monday())
                .or_insert_with(|| (wd.to_string(), Vec::new()));
            entry.1.push(o.record.outage_id.clone());
        }
    }
    let mut out: Vec<TimeCluster> = by_day
        .into_iter()
        .filter(|(_, (_, ids))| ids.len() >= 2)
        .map(|(_, (label, ids))| TimeCluster {
            label,
            count: ids.len(),
            outage_ids: ids,
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
    out
}

fn detect_flapping_episodes(sorted_outages: &[DatedOutage]) -> Vec<FlappingEpisode> {
    let mut episodes = Vec::new();
    let dated: Vec<&DatedOutage> = sorted_outages
        .iter()
        .filter(|o| o.start_ts.is_some())
        .collect();
    if dated.len() < 2 {
        return episodes;
    }

    let mut cluster: Vec<&DatedOutage> = vec![dated[0]];
    for item in dated.into_iter().skip(1) {
        let prev_ts = cluster
            .last()
            .and_then(|c| c.start_ts)
            .unwrap_or_else(Utc::now);
        let cur_ts = item.start_ts.unwrap_or_else(Utc::now);
        if (cur_ts - prev_ts).num_minutes() <= 60 {
            cluster.push(item);
        } else {
            if cluster.len() >= 2 {
                episodes.push(build_flapping_episode(&cluster));
            }
            cluster = vec![item];
        }
    }
    if cluster.len() >= 2 {
        episodes.push(build_flapping_episode(&cluster));
    }
    episodes
}

fn build_flapping_episode(cluster: &[&DatedOutage]) -> FlappingEpisode {
    let first = cluster[0];
    let last = cluster[cluster.len() - 1];
    let mins = match (first.start_ts, last.start_ts) {
        (Some(s), Some(e)) => (e - s).num_minutes().max(1) as u64,
        _ => 0,
    };
    FlappingEpisode {
        start_time: first.record.start_time.clone(),
        end_time: last.record.start_time.clone(),
        outage_count: cluster.len(),
        window_mins: mins,
        outage_ids: cluster.iter().map(|c| c.record.outage_id.clone()).collect(),
    }
}

fn detect_cascading_failures(
    parent_outages: &[DatedOutage],
    dependents: &[(String, String, Vec<DatedOutage>)],
) -> Vec<CascadingCorrelation> {
    let mut correlations = Vec::new();
    for p in parent_outages {
        let Some(p_ts) = p.start_ts else {
            continue;
        };
        for (dep_id, dep_name, dep_list) in dependents {
            for d in dep_list {
                let Some(d_ts) = d.start_ts else {
                    continue;
                };
                let delta = (d_ts - p_ts).num_seconds();
                if delta.abs() <= 300 {
                    let direction = if delta > 0 {
                        "downstream"
                    } else if delta < 0 {
                        "upstream"
                    } else {
                        "simultaneous"
                    };
                    correlations.push(CascadingCorrelation {
                        parent_outage_id: p.record.outage_id.clone(),
                        parent_start_time: p.record.start_time.clone(),
                        dependent_monitor_id: dep_id.clone(),
                        dependent_monitor_name: dep_name.clone(),
                        dependent_outage_id: d.record.outage_id.clone(),
                        dependent_start_time: d.record.start_time.clone(),
                        delta_secs: delta,
                        direction: direction.to_string(),
                    });
                }
            }
        }
    }
    correlations
}

fn synthesize_outage_root_cause(
    days: u32,
    outages: &[DatedOutage],
    hour_clusters: &[TimeCluster],
    flapping: &[FlappingEpisode],
    cascading: &[CascadingCorrelation],
    parent: &MonitorRecord,
    recent_non_up_events: &[EventRecord],
) -> String {
    let total_outages = outages.len();
    if total_outages == 0 {
        if parent.status.is_issue() {
            let dur = parent
                .duration
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map(|d| format!("duration {d}"))
                .unwrap_or_else(|| "duration unknown".to_string());
            let reason = parent
                .outage_reason
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(|r| format!("; reason: {r}"))
                .unwrap_or_default();
            return format!(
                "Zero Down outages recorded in the last {days} days, however monitor is currently in {} state ({dur}{reason}).",
                parent.status.label()
            );
        }
        if let Some(latest_ev) = recent_non_up_events.first() {
            let trimmed_reason = latest_ev.reason.trim();
            let reason = if trimmed_reason.is_empty() {
                "unspecified alarm"
            } else {
                trimmed_reason
            };
            return format!(
                "Zero Down outages recorded in the last {days} days, however {} recent {} event(s) were observed (latest at {}: {reason}).",
                recent_non_up_events.len(),
                latest_ev.severity,
                latest_ev.timestamp
            );
        }
        return format!("Zero outages recorded in the last {days} days.");
    }

    let mut signals = Vec::new();
    if !cascading.is_empty() {
        signals.push(format!(
            "{} cascading failure correlation(s) within ±5m of dependent monitor outages",
            cascading.len()
        ));
    }
    if !flapping.is_empty() {
        signals.push(format!(
            "{} flapping episode(s) (rapid repeated outages within 60m)",
            flapping.len()
        ));
    }
    if let Some(top_hour) = hour_clusters.first() {
        signals.push(format!(
            "recurring outage spike around {} ({}x)",
            top_hour.label, top_hour.count
        ));
    }

    let latest_reason = outages
        .last()
        .map(|o| o.record.reason.trim())
        .filter(|r| !r.is_empty())
        .unwrap_or("unspecified reason");

    if signals.is_empty() {
        format!(
            "{total_outages} isolated outage(s) in {days}d with no recurring/flapping pattern; latest reason: {latest_reason}."
        )
    } else {
        format!(
            "{total_outages} outage(s) in {days}d showing {}; latest reason: {latest_reason}.",
            signals.join("; ")
        )
    }
}

fn extract_opt_str_from_extra(extra: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(val) = extra.get(*k) {
            match val {
                Value::String(s) if !s.trim().is_empty() => return Some(s.trim().to_string()),
                Value::Number(n) => return Some(n.to_string()),
                _ => {}
            }
        }
    }
    None
}

fn extract_string_list_from_extra(extra: &Map<String, Value>, keys: &[&str]) -> Vec<String> {
    for k in keys {
        if let Some(Value::Array(arr)) = extra.get(*k) {
            let items: Vec<String> = arr
                .iter()
                .filter_map(|v| match v {
                    Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .collect();
            if !items.is_empty() {
                return items;
            }
        }
    }
    Vec::new()
}

fn notification_channels_disabled(np: &RawNotificationProfile) -> bool {
    let any_flag_set = np.notify_email.is_some()
        || np.notify_sms.is_some()
        || np.notify_voice.is_some()
        || np.notify_push.is_some();

    let all_bools_off = np.notify_email == Some(false)
        && np.notify_sms == Some(false)
        && np.notify_voice == Some(false)
        && np.notify_push == Some(false);

    if any_flag_set && all_bools_off && np.down_alert_channels.is_empty() {
        return true;
    }

    if let Some(Value::Array(arr)) = np.extra.get("down_alert_channels")
        && arr.is_empty()
        && !any_flag_set
    {
        return true;
    }

    false
}

fn status_value_looks_inactive(val: &Value) -> bool {
    match val {
        Value::Number(n) => matches!(n.as_i64(), Some(0 | 2)),
        Value::String(s) => {
            let lower = s.trim().to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "inactive" | "disabled" | "broken" | "failed" | "error" | "0"
            )
        }
        _ => false,
    }
}

fn inspect_threshold_profile(
    mon: Option<&MonitorRecord>,
    tp: &RawThresholdProfile,
    out: &mut Vec<ThresholdMisconfig>,
) {
    let mut flat: BTreeMap<String, f64> = BTreeMap::new();
    for (k, v) in &tp.extra {
        if k == "thresholds" {
            collect_numeric_fields(v, &mut flat);
        } else if let Some(n) = value_as_f64(v) {
            flat.insert(k.to_ascii_lowercase(), n);
        }
    }

    let mon_id = mon.map(|m| m.monitor_id.clone());
    let mon_name = mon.map(|m| m.name.clone());
    let mtype = mon
        .map(|m| m.monitor_type.as_str())
        .or(tp.monitor_type.as_deref())
        .unwrap_or("")
        .to_ascii_uppercase();

    // 1. CPU/Memory/Disk threshold < 20%
    for (k, v) in &flat {
        let is_resource_metric = k.contains("cpu") || k.contains("mem") || k.contains("disk");
        let is_util_threshold = is_resource_metric
            && (k.contains("trouble") || k.contains("critical") || k.contains("threshold"))
            && !k.contains("count");
        if is_util_threshold && *v < 20.0 {
            out.push(ThresholdMisconfig {
                monitor_id: mon_id.clone(),
                monitor_name: mon_name.clone(),
                profile_id: tp.profile_id.clone(),
                profile_name: tp.profile_name.clone(),
                severity: "high".to_string(),
                field: k.clone(),
                value: format!("{v}%"),
                reason: format!(
                    "Resource threshold '{k}' is unrealistically low ({v}% < 20%), likely missing a digit (e.g. 95%)."
                ),
                recommendation: "Raise trouble threshold to 80–90% and critical to 90–95%.".to_string(),
            });
        }
    }

    // 2. Inverted thresholds (trouble >= critical)
    for (k, trouble_v) in &flat {
        if let Some(prefix) = k.strip_suffix("_trouble") {
            let crit_key = format!("{prefix}_critical");
            if let Some(crit_v) = flat.get(&crit_key)
                && *trouble_v >= *crit_v
            {
                out.push(ThresholdMisconfig {
                    monitor_id: mon_id.clone(),
                    monitor_name: mon_name.clone(),
                    profile_id: tp.profile_id.clone(),
                    profile_name: tp.profile_name.clone(),
                    severity: "critical".to_string(),
                    field: format!("{k}/{crit_key}"),
                    value: format!("trouble={trouble_v}, critical={crit_v}"),
                    reason: "Inverted threshold: trouble threshold is >= critical threshold."
                        .to_string(),
                    recommendation:
                        "Ensure trouble threshold is strictly lower than critical threshold."
                            .to_string(),
                });
            }
        }
    }
    if let (Some(t), Some(c)) = (flat.get("trouble_limit"), flat.get("critical_limit"))
        && *t >= *c
    {
        out.push(ThresholdMisconfig {
            monitor_id: mon_id.clone(),
            monitor_name: mon_name.clone(),
            profile_id: tp.profile_id.clone(),
            profile_name: tp.profile_name.clone(),
            severity: "critical".to_string(),
            field: "trouble_limit/critical_limit".to_string(),
            value: format!("trouble={t}, critical={c}"),
            reason: "Inverted threshold: trouble_limit >= critical_limit.".to_string(),
            recommendation: "Set trouble_limit < critical_limit.".to_string(),
        });
    }

    // 3. Unrealistic HTTP/URL response time threshold <= 0 or < 50ms
    let is_http_type = matches!(mtype.as_str(), "URL" | "RESTAPI" | "WEBSITEDEFACEMENT" | "");
    for (k, v) in &flat {
        if k.contains("response_time") && (*v <= 0.0 || (is_http_type && *v < 50.0)) {
            out.push(ThresholdMisconfig {
                monitor_id: mon_id.clone(),
                monitor_name: mon_name.clone(),
                profile_id: tp.profile_id.clone(),
                profile_name: tp.profile_name.clone(),
                severity: "medium".to_string(),
                field: k.clone(),
                value: format!("{v} ms"),
                reason: format!(
                    "Response-time threshold '{k}' ({v} ms) is <= 0 or < 50ms for HTTP/URL polling."
                ),
                recommendation: "Set HTTP response-time thresholds to >= 500–2000ms.".to_string(),
            });
        }
    }

    // 4. Invalid poll count <= 0
    for (k, v) in &flat {
        if k.contains("poll_count") && *v <= 0.0 {
            out.push(ThresholdMisconfig {
                monitor_id: mon_id.clone(),
                monitor_name: mon_name.clone(),
                profile_id: tp.profile_id.clone(),
                profile_name: tp.profile_name.clone(),
                severity: "high".to_string(),
                field: k.clone(),
                value: format!("{v}"),
                reason: format!("Invalid poll count '{k}' ({v} <= 0)."),
                recommendation:
                    "Set poll count to at least 1 (2–3 recommended to prevent transient flaps)."
                        .to_string(),
            });
        }
    }
}

fn collect_numeric_fields(val: &Value, out: &mut BTreeMap<String, f64>) {
    if let Value::Object(map) = val {
        for (k, v) in map {
            if let Some(n) = value_as_f64(v) {
                out.insert(k.to_ascii_lowercase(), n);
            } else if v.is_object() {
                collect_numeric_fields(v, out);
            }
        }
    }
}

fn value_as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().trim_end_matches('%').trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn has_matching_alert_log(
    monitor_id: &str,
    outage: &DatedOutage,
    alert_logs: &[RawAlertLogItem],
) -> bool {
    for log in alert_logs {
        if log.monitor_id != monitor_id {
            continue;
        }
        if let Some(ref oid) = log.outage_id
            && oid == &outage.record.outage_id
        {
            return true;
        }
        if let (Some(o_ts), Some(l_ts)) = (outage.start_ts, parse_timestamp_utc(&log.sent_time)) {
            let diff_secs = (l_ts - o_ts).num_seconds();
            if (-600..=1800).contains(&diff_secs) {
                return true;
            }
        }
    }
    false
}

fn combine_date_time(date: Option<&str>, time: Option<&str>) -> Option<String> {
    match (
        date.map(str::trim).filter(|s| !s.is_empty()),
        time.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(d), Some(t)) => {
            if t.contains('T') || t.contains('-') {
                Some(t.to_string())
            } else {
                Some(format!("{d}T{t}Z"))
            }
        }
        (None, Some(t)) => Some(t.to_string()),
        (Some(d), None) => Some(d.to_string()),
        (None, None) => None,
    }
}

fn is_recurring_type(mtype: &str) -> bool {
    let lower = mtype.trim().to_ascii_lowercase();
    lower.contains("recurr") || lower == "daily" || lower == "weekly" || lower == "monthly"
}

fn value_to_label(val: &Value) -> String {
    match val {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn window_covers_monitor(
    win: &RawMaintenanceWindow,
    monitor_id: &str,
    all_monitors: &[MonitorRecord],
) -> bool {
    if win
        .selection_type
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("all"))
        || (win.monitors.is_empty() && win.monitor_groups.is_empty())
    {
        return true;
    }
    if win.monitors.iter().any(|m| m == monitor_id) {
        return true;
    }
    if !win.monitor_groups.is_empty()
        && let Some(mon) = all_monitors.iter().find(|m| m.monitor_id == monitor_id)
    {
        return mon
            .group_ids
            .iter()
            .any(|gid| win.monitor_groups.contains(gid));
    }
    false
}

fn window_hour_utc(win: &RawMaintenanceWindow, start_ts: Option<DateTime<Utc>>) -> Option<u32> {
    if let Some(ts) = start_ts {
        return Some(ts.hour());
    }
    let raw_time = win.start_time.as_deref()?.trim();
    for fmt in ["%H:%M:%S", "%H:%M"] {
        if let Ok(t) = NaiveTime::parse_from_str(raw_time, fmt) {
            return Some(t.hour());
        }
    }
    None
}

fn outage_overlaps_window(
    outage: &DatedOutage,
    win: &RawMaintenanceWindow,
    win_start: Option<DateTime<Utc>>,
    win_end: Option<DateTime<Utc>>,
    is_recurring: bool,
) -> bool {
    let Some(o_ts) = outage.start_ts else {
        return false;
    };
    if is_recurring {
        let start_hms = win.start_time.as_deref().and_then(|s| {
            parse_time_of_day(s).or_else(|| parse_timestamp_utc(s).map(|dt| dt.time()))
        });
        let end_hms = win.end_time.as_deref().and_then(|s| {
            parse_time_of_day(s).or_else(|| parse_timestamp_utc(s).map(|dt| dt.time()))
        });
        if let (Some(st), Some(et)) = (start_hms, end_hms) {
            let t = o_ts.time();
            return if st <= et {
                t >= st && t <= et
            } else {
                t >= st || t <= et
            };
        }
    }

    match (win_start, win_end) {
        (Some(ws), Some(we)) => o_ts >= ws && o_ts <= we,
        _ => false,
    }
}

fn parse_time_of_day(raw: &str) -> Option<NaiveTime> {
    let trimmed = raw.trim().trim_end_matches('Z');
    for fmt in ["%H:%M:%S", "%H:%M"] {
        if let Ok(t) = NaiveTime::parse_from_str(trimmed, fmt) {
            return Some(t);
        }
    }
    None
}

fn auto_route_dependency_source(monitor_type: &str) -> &'static str {
    let upper = monitor_type.trim().to_ascii_uppercase();
    if upper.contains("APM") || upper.contains("INSIGHT") || upper.contains("APPLICATION") {
        "apm"
    } else if upper.contains("NETWORK")
        || upper.contains("ROUTER")
        || upper.contains("SWITCH")
        || upper.contains("SNMP")
    {
        "network"
    } else if matches!(
        upper.as_str(),
        "URL"
            | "HOMEPAGE"
            | "WEBSITEDEFACEMENT"
            | "DNS"
            | "SSL_CERT"
            | "BRANDREPUTATION"
            | "RESTAPI"
            | "PORT"
            | "PING"
            | "BGP"
            | "ISP"
    ) {
        "monitor_config"
    } else {
        "cloud"
    }
}

fn extract_dependency_refs(
    val: &Value,
    root_id: &str,
    source_label: &'static str,
    out: &mut Vec<(String, String, &'static str)>,
) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                extract_dep_entry(item, "dependent", root_id, source_label, out);
            }
        }
        Value::Object(map) => {
            for (key, rel) in [
                ("upstream", "upstream"),
                ("upstream_monitors", "upstream"),
                ("parents", "upstream"),
                ("downstream", "downstream"),
                ("downstream_monitors", "downstream"),
                ("children", "downstream"),
                ("dependent_monitors", "dependent"),
                ("dependents", "dependent"),
                ("neighbors", "dependent"),
                ("nodes", "dependent"),
                ("services", "dependent"),
            ] {
                if let Some(sub) = map.get(key) {
                    if let Value::Array(arr) = sub {
                        for item in arr {
                            extract_dep_entry(item, rel, root_id, source_label, out);
                        }
                    } else if sub.is_object() {
                        extract_dependency_refs(sub, root_id, source_label, out);
                    }
                }
            }

            if let Some(Value::Array(edges)) = map.get("edges").or_else(|| map.get("links")) {
                for edge in edges {
                    if let Value::Object(em) = edge {
                        let from =
                            extract_dep_id(em, &["source", "from", "parent_id", "monitor_id"]);
                        let to = extract_dep_id(em, &["target", "to", "child_id", "dependent_id"]);
                        match (from, to) {
                            (Some(f), Some(t)) if f == root_id && t != root_id => {
                                out.push((t, "downstream".to_string(), source_label));
                            }
                            (Some(f), Some(t)) if t == root_id && f != root_id => {
                                out.push((f, "upstream".to_string(), source_label));
                            }
                            (Some(f), Some(t)) => {
                                if f != root_id {
                                    out.push((f, "dependent".to_string(), source_label));
                                }
                                if t != root_id {
                                    out.push((t, "dependent".to_string(), source_label));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            if let Some(sub) = map.get("service_map").or_else(|| map.get("topology")) {
                extract_dependency_refs(sub, root_id, source_label, out);
            }
        }
        _ => {}
    }
}

fn extract_dep_entry(
    val: &Value,
    default_rel: &str,
    root_id: &str,
    source_label: &'static str,
    out: &mut Vec<(String, String, &'static str)>,
) {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if !trimmed.is_empty() && trimmed != root_id {
                out.push((trimmed.to_string(), default_rel.to_string(), source_label));
            }
        }
        Value::Object(map) => {
            if let Some(id) = extract_dep_id(
                map,
                &["monitor_id", "resource_id", "service_id", "node_id", "id"],
            ) && id != root_id
            {
                let rel = map
                    .get("relation")
                    .or_else(|| map.get("direction"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(default_rel);
                out.push((id, rel.to_string(), source_label));
            }
            for nested_key in ["children", "dependents", "downstream", "upstream"] {
                if let Some(Value::Array(arr)) = map.get(nested_key) {
                    let child_rel = if nested_key == "upstream" {
                        "upstream"
                    } else {
                        "downstream"
                    };
                    for item in arr {
                        extract_dep_entry(item, child_rel, root_id, source_label, out);
                    }
                }
            }
        }
        _ => {}
    }
}

fn extract_dep_id(map: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(v) = map.get(*k) {
            match v {
                Value::String(s) if !s.trim().is_empty() => return Some(s.trim().to_string()),
                Value::Number(n) => return Some(n.to_string()),
                _ => {}
            }
        }
    }
    None
}

fn is_azure_monitor(mon: &MonitorRecord, cfg: Option<&RawMonitorConfig>) -> bool {
    if mon.monitor_type.to_ascii_uppercase().contains("AZURE") {
        return true;
    }
    if let Some(target) = mon.target.as_deref()
        && target.to_ascii_lowercase().contains("azure")
    {
        return true;
    }
    if let Some(c) = cfg {
        for (k, v) in &c.extra {
            let kl = k.to_ascii_lowercase();
            if (kl.contains("azure") || kl == "cloud_provider" || kl == "subscription_id")
                && let Value::String(s) = v
                && !s.trim().is_empty()
                && (kl.contains("azure")
                    || kl == "subscription_id"
                    || s.to_ascii_lowercase().contains("azure"))
            {
                return true;
            }
        }
    }
    false
}

fn collect_monitor_profile_ids(cfg: Option<&RawMonitorConfig>) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Some(c) = cfg else {
        return ids;
    };
    for key in [
        "threshold_profile_id",
        "threshold_id",
        "notification_profile_id",
        "notification_id",
    ] {
        if let Some(id) = extract_opt_str_from_extra(&c.extra, &[key]) {
            ids.insert(id);
        }
    }
    for gid in &c.monitor_groups {
        ids.insert(gid.clone());
    }
    for gid in extract_string_list_from_extra(&c.extra, &["user_group_ids", "user_groups"]) {
        ids.insert(gid);
    }
    ids
}

fn evaluate_correlation_window(
    ts_str: &str,
    anchor_ts: Option<DateTime<Utc>>,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
) -> Option<(Option<i64>, bool)> {
    let ts = parse_timestamp_utc(ts_str)?;
    if ts < window_start || ts > window_end {
        return None;
    }
    let delta_mins = anchor_ts.map(|a| (ts - a).num_minutes());
    let correlated = delta_mins.is_some_and(|m| m.abs() <= 60);
    Some((delta_mins, correlated))
}

fn normalize_audit_events(
    items: Vec<RawAuditLogItem>,
    target: &MonitorRecord,
    related_ids: &HashSet<String>,
    anchor_ts: Option<DateTime<Utc>>,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
) -> Vec<ActivityChangeEvent> {
    let mut out = Vec::new();
    for item in items {
        let matches_target = item
            .resource_id
            .as_deref()
            .is_some_and(|rid| rid == target.monitor_id || related_ids.contains(rid))
            || item
                .resource_name
                .as_deref()
                .is_some_and(|rn| rn.eq_ignore_ascii_case(&target.name))
            || item.resource_id.is_none() && item.resource_name.is_none();
        if !matches_target {
            continue;
        }
        let Some((delta_mins, correlated)) =
            evaluate_correlation_window(&item.timestamp, anchor_ts, window_start, window_end)
        else {
            continue;
        };
        out.push(ActivityChangeEvent {
            event_id: item
                .audit_id
                .unwrap_or_else(|| format!("aud-{}", item.timestamp)),
            timestamp: item.timestamp,
            source: "audit_log".to_string(),
            action: item.action.unwrap_or_else(|| "CONFIG_UPDATE".to_string()),
            actor: item.performed_by,
            description: item.description.unwrap_or_default(),
            delta_from_incident_mins: delta_mins,
            correlated,
        });
    }
    out
}

fn normalize_infra_events(
    items: Vec<RawInfraEventItem>,
    target: &MonitorRecord,
    anchor_ts: Option<DateTime<Utc>>,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
) -> Vec<ActivityChangeEvent> {
    let mut out = Vec::new();
    for item in items {
        let matches_target = item
            .monitor_id
            .as_deref()
            .is_some_and(|mid| mid == target.monitor_id)
            || item
                .monitor_name
                .as_deref()
                .is_some_and(|mn| mn.eq_ignore_ascii_case(&target.name))
            || item.monitor_id.is_none() && item.monitor_name.is_none();
        if !matches_target {
            continue;
        }
        let Some((delta_mins, correlated)) =
            evaluate_correlation_window(&item.timestamp, anchor_ts, window_start, window_end)
        else {
            continue;
        };
        out.push(ActivityChangeEvent {
            event_id: item
                .event_id
                .unwrap_or_else(|| format!("inf-{}", item.timestamp)),
            timestamp: item.timestamp,
            source: "infra_event".to_string(),
            action: item
                .event_type
                .or(item.severity)
                .unwrap_or_else(|| "INFRA_EVENT".to_string()),
            actor: item.source,
            description: item.message.unwrap_or_default(),
            delta_from_incident_mins: delta_mins,
            correlated,
        });
    }
    out
}

fn normalize_azure_events(
    items: Vec<RawAzureActivityItem>,
    target: &MonitorRecord,
    anchor_ts: Option<DateTime<Utc>>,
    window_start: DateTime<Utc>,
    window_end: DateTime<Utc>,
) -> Vec<ActivityChangeEvent> {
    let mut out = Vec::new();
    for item in items {
        let matches_target = item
            .monitor_id
            .as_deref()
            .is_some_and(|mid| mid == target.monitor_id)
            || item.monitor_id.is_none();
        if !matches_target {
            continue;
        }
        let Some((delta_mins, correlated)) =
            evaluate_correlation_window(&item.timestamp, anchor_ts, window_start, window_end)
        else {
            continue;
        };
        out.push(ActivityChangeEvent {
            event_id: item
                .event_id
                .unwrap_or_else(|| format!("az-{}", item.timestamp)),
            timestamp: item.timestamp,
            source: "azure_activity".to_string(),
            action: item
                .operation_name
                .unwrap_or_else(|| "AZURE_ACTIVITY".to_string()),
            actor: item.caller,
            description: item.description.or(item.status).unwrap_or_default(),
            delta_from_incident_mins: delta_mins,
            correlated,
        });
    }
    out
}

fn build_attribution_verdict(
    target: &MonitorRecord,
    attribution: ChangeAttribution,
    confidence: &str,
    internal_corr_count: usize,
    external_corr_count: usize,
    azure_checked: bool,
) -> String {
    let az_note = if azure_checked {
        "Azure Activity Logs included"
    } else {
        "Azure Activity Logs skipped (non-Azure monitor)"
    };
    match attribution {
        ChangeAttribution::InternalOurEnd => format!(
            "INTERNAL_OUR_END (confidence: {confidence}): {internal_corr_count} Site24x7 audit config change(s) correlated within ±60m of incident on {} ({}); {az_note}.",
            target.name, target.monitor_id
        ),
        ChangeAttribution::ExternalEnd => format!(
            "EXTERNAL_END (confidence: {confidence}): {external_corr_count} external infrastructure/cloud event(s) correlated within ±60m of incident on {} ({}); {az_note}.",
            target.name, target.monitor_id
        ),
        ChangeAttribution::BothInternalAndExternal => format!(
            "BOTH_INTERNAL_AND_EXTERNAL (confidence: {confidence}): {internal_corr_count} internal audit change(s) and {external_corr_count} external/cloud event(s) correlated within ±60m on {} ({}); {az_note}.",
            target.name, target.monitor_id
        ),
        ChangeAttribution::NoCorrelatedChange => format!(
            "NO_CORRELATED_CHANGE: No internal audit or external infrastructure changes found within ±60m of incident on {} ({}); {az_note}.",
            target.name, target.monitor_id
        ),
    }
}

// ---------------------------------------------------------------------------
// Subtask 6: IT Automation Audit / KB / Apply & Full RCA Orchestrator
// ---------------------------------------------------------------------------

impl Site24x7Service {
    /// Subtask 6 (Tool A — Read-Only): Audits existing `/it_automation` definitions and
    /// monitor action mappings, identifying applicable automations, zero-monitor unmapped
    /// org automations, and missing KB-recommended automations.
    pub async fn audit_it_automations(
        &self,
        monitor_id: &str,
        refresh: Option<bool>,
    ) -> Result<ItAutomationAuditReport, AppError> {
        let (monitors, cache_hit, fetched_at) = self
            .load_enriched_monitors_cached(refresh.unwrap_or(false))
            .await?;
        let target = find_monitor(&monitors, monitor_id)?.clone();

        let client = self.client().clone();
        let endpoints = self.rca_endpoints().clone();
        let target_id = target.monitor_id.clone();

        let auto_fut = async {
            let mut w = Vec::new();
            let list = fetch_it_automations(&client, &endpoints, &mut w).await;
            (list, w)
        };
        let detail_path = format!("/monitors/{target_id}");
        let detail_fut = client.get::<RawMonitorConfig>(&detail_path);
        let cfg_fut = client.get_monitors_metadata_shared();

        let ((raw_automations, warnings), detail_res, cfg_res) =
            tokio::join!(auto_fut, detail_fut, cfg_fut);

        let mut mapped_by_action: HashMap<String, HashSet<String>> = HashMap::new();
        for raw in &raw_automations {
            let entry = mapped_by_action.entry(raw.action_id.clone()).or_default();
            for mid in &raw.monitors {
                let m = mid.trim();
                if !m.is_empty() {
                    entry.insert(m.to_string());
                }
            }
        }
        if let Ok(cfgs) = cfg_res {
            for cfg in cfgs.iter() {
                for aid in cfg.extract_action_ids() {
                    mapped_by_action
                        .entry(aid)
                        .or_default()
                        .insert(cfg.monitor_id.clone());
                }
            }
        }
        if let Ok(detail_cfg) = detail_res {
            for aid in detail_cfg.extract_action_ids() {
                mapped_by_action
                    .entry(aid)
                    .or_default()
                    .insert(target_id.clone());
            }
        }

        let mut available_automations = Vec::new();
        let mut unmapped_automations = Vec::new();
        let mut mapped_to_target_records = Vec::new();

        for raw in raw_automations {
            if raw.action_id.trim().is_empty() && raw.action_name.trim().is_empty() {
                continue;
            }
            let mut mapped_ids: Vec<String> = mapped_by_action
                .get(&raw.action_id)
                .into_iter()
                .flat_map(|s| s.iter().cloned())
                .collect();
            mapped_ids.sort();
            mapped_ids.dedup();

            let mapped_to_target = mapped_ids.iter().any(|id| id == &target_id);
            let type_label = automation_kb::normalize_action_type_label(&raw.action_type);
            let status_label = automation_status_label(&raw.status, raw.is_enabled);
            let app_reason = automation_kb::applicability_reason(
                &raw.action_name,
                &type_label,
                raw.applicable_type.as_deref(),
                &target,
            );

            let is_unmapped = mapped_ids.is_empty();
            if is_unmapped {
                unmapped_automations.push(ItAutomationRecord {
                    action_id: raw.action_id.clone(),
                    name: raw.action_name.clone(),
                    action_type: type_label.clone(),
                    status: status_label.clone(),
                    mapped_monitor_ids: Vec::new(),
                    mapped_to_target: false,
                    applicability_reason: app_reason.clone().unwrap_or_else(|| {
                        "Unmapped org automation (currently mapped to 0 monitors)".to_string()
                    }),
                });
            }

            if mapped_to_target || app_reason.is_some() {
                let rec = ItAutomationRecord {
                    action_id: raw.action_id,
                    name: raw.action_name,
                    action_type: type_label,
                    status: status_label,
                    mapped_monitor_ids: mapped_ids,
                    mapped_to_target,
                    applicability_reason: if mapped_to_target {
                        "Currently mapped to target monitor".to_string()
                    } else {
                        app_reason.unwrap_or_else(|| "Applicable by monitor type".to_string())
                    },
                };
                if mapped_to_target {
                    mapped_to_target_records.push(rec.clone());
                }
                available_automations.push(rec);
            }
        }

        let kb_candidates = automation_kb::recommend_for_monitor(&target);
        let recommended_missing_from_kb: Vec<KbAutomationRecommendation> = kb_candidates
            .into_iter()
            .filter(|rec| {
                !mapped_to_target_records.iter().any(|existing| {
                    automation_kb::kb_matches_existing(rec, &existing.name, &existing.action_type)
                })
            })
            .collect();

        let remediation_hint = if let Some(reusable) = available_automations
            .iter()
            .find(|a| !a.mapped_to_target && a.mapped_monitor_ids.is_empty())
            .or_else(|| available_automations.iter().find(|a| !a.mapped_to_target))
        {
            format!(
                "Reusable automation '{}' ({}) is already defined. Preview mapping via apply_it_automation(mode=\"reuse\", automation_id=\"{}\", destination_monitor_ids=[\"{}\"], dry_run=true).",
                reusable.name, reusable.action_id, reusable.action_id, target.monitor_id
            )
        } else if let Some(kb) = recommended_missing_from_kb.first() {
            format!(
                "Missing KB-recommended '{}' ({}). Preview creation + mapping via apply_it_automation(mode=\"create\", name=\"{}\", action_type=\"{}\", destination_monitor_ids=[\"{}\"], dry_run=true).",
                kb.template_id, kb.action_type, kb.name, kb.action_type, target.monitor_id
            )
        } else {
            format!(
                "Target monitor {} ({}) already has matching IT Automation coverage.",
                target.name, target.monitor_id
            )
        };

        Ok(ItAutomationAuditReport {
            monitor_id: target.monitor_id,
            monitor_name: target.name,
            monitor_type: target.monitor_type,
            available_automations,
            unmapped_automations,
            recommended_missing_from_kb,
            remediation_hint,
            warnings,
            cache_hit,
            fetched_at: fetched_at.to_rfc3339(),
        })
    }

    /// Subtask 6 (Tool B — Safe Remediation): Creates a new IT Automation or reuses an existing
    /// `automation_id`, and maps it onto `destination_monitor_ids`.
    ///
    /// Strictly executes ZERO write HTTP calls unless `dry_run == Some(false)` AND
    /// `confirm == Some(true)`.
    #[allow(clippy::too_many_arguments)]
    pub async fn apply_it_automation(
        &self,
        mode: &str,
        destination_monitor_ids: &[String],
        automation_id: Option<&str>,
        name: Option<&str>,
        action_type: Option<&str>,
        config: Option<&Value>,
        dry_run: Option<bool>,
        confirm: Option<bool>,
    ) -> Result<ItAutomationApplyResult, AppError> {
        let mode_norm = mode.trim().to_ascii_lowercase();
        if !matches!(mode_norm.as_str(), "reuse" | "create") {
            return Err(AppError::InvalidArgument(format!(
                "Invalid apply_it_automation mode '{mode}'. Expected 'reuse' or 'create'."
            )));
        }

        let cleaned_targets: Vec<String> = destination_monitor_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if cleaned_targets.is_empty() {
            return Err(AppError::InvalidArgument(
                "destination_monitor_ids must contain at least one monitor ID or name.".to_string(),
            ));
        }

        let dry_run_flag = dry_run.unwrap_or(true);
        let confirm_flag = confirm.unwrap_or(false);
        let should_execute = !dry_run_flag && confirm_flag;

        let reuse_id = automation_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let create_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let create_type = action_type
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let create_payload = if mode_norm == "reuse" {
            if reuse_id.is_none() {
                return Err(AppError::InvalidArgument(
                    "automation_id is required when mode is 'reuse'.".to_string(),
                ));
            }
            None
        } else {
            let cname = create_name.as_deref().ok_or_else(|| {
                AppError::InvalidArgument("name is required when mode is 'create'.".to_string())
            })?;
            let ctype = create_type.as_deref().ok_or_else(|| {
                AppError::InvalidArgument(
                    "action_type is required when mode is 'create'.".to_string(),
                )
            })?;
            Some(build_it_automation_create_payload(cname, ctype, config)?)
        };

        let (monitors, _, _) = self.load_enriched_monitors_cached(false).await?;
        let mut resolved_ids = Vec::new();
        for raw_target in &cleaned_targets {
            let mon = find_monitor(&monitors, raw_target)?;
            if !resolved_ids.contains(&mon.monitor_id) {
                resolved_ids.push(mon.monitor_id.clone());
            }
        }

        let cached_cfgs: HashMap<String, RawMonitorConfig> = self
            .client()
            .get_monitors_metadata_cached()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|c| (c.monitor_id.clone(), c))
            .collect();

        let auto_path = self.rca_endpoints().it_automation_path().to_string();
        let placeholder_action_id = reuse_id
            .clone()
            .unwrap_or_else(|| "<newly_created_action_id>".to_string());

        let mut planned_requests = Vec::new();
        if let Some(ref payload) = create_payload {
            planned_requests.push(PlannedWriteRequest {
                method: "POST".to_string(),
                path: auto_path.clone(),
                body: payload.clone(),
                description: format!(
                    "Create IT Automation '{}'",
                    create_name.as_deref().unwrap_or("automation")
                ),
            });
        }
        for mid in &resolved_ids {
            let base_map = cached_cfgs
                .get(mid)
                .and_then(|c| serde_json::to_value(c).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            let merged_body =
                build_merged_monitor_put_payload(base_map, Some(&placeholder_action_id), None);
            planned_requests.push(PlannedWriteRequest {
                method: "PUT".to_string(),
                path: format!("/monitors/{mid}"),
                body: merged_body,
                description: format!("Map automation '{placeholder_action_id}' to monitor {mid}"),
            });
        }

        if !should_execute {
            return Ok(ItAutomationApplyResult {
                executed: false,
                dry_run: dry_run_flag,
                confirm: confirm_flag,
                mode: mode_norm,
                automation_id: reuse_id,
                destination_monitor_ids: resolved_ids,
                mapped_monitors: Vec::new(),
                planned_requests,
                summary: format!(
                    "DRY RUN ONLY (executed=false): {} HTTP write request(s) planned. Re-run with dry_run=false and confirm=true to apply.",
                    if create_payload.is_some() { "create + map" } else { "map" }
                ),
                warnings: vec![
                    "No changes were made. Pass dry_run=false and confirm=true after reviewing planned_requests.".to_string(),
                ],
            });
        }

        let mut warnings = Vec::new();
        let final_action_id = if let Some(payload) = create_payload {
            let resp: Value = self.client().post_json(&auto_path, &payload).await?;
            extract_created_action_id(&resp).ok_or_else(|| AppError::ApiError {
                code: -1,
                message: format!(
                    "POST {auto_path} succeeded but did not return action_id/id in data: {resp}"
                ),
            })?
        } else {
            reuse_id.expect("validated above")
        };

        let mut mapped_monitors = Vec::new();
        for mid in &resolved_ids {
            let base_map = match self
                .client()
                .get::<Value>(&format!("/monitors/{mid}"))
                .await
            {
                Ok(Value::Object(map)) => map,
                Ok(_) => cached_cfgs
                    .get(mid)
                    .and_then(|c| serde_json::to_value(c).ok())
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default(),
                Err(err) => {
                    warnings.push(format!(
                        "Could not refresh /monitors/{mid} before PUT ({err}); using cached monitor config."
                    ));
                    cached_cfgs
                        .get(mid)
                        .and_then(|c| serde_json::to_value(c).ok())
                        .and_then(|v| v.as_object().cloned())
                        .unwrap_or_default()
                }
            };
            let put_body = build_merged_monitor_put_payload(base_map, Some(&final_action_id), None);
            let _: Value = self
                .client()
                .put_json(&format!("/monitors/{mid}"), &put_body)
                .await?;
            mapped_monitors.push(mid.clone());
        }

        Ok(ItAutomationApplyResult {
            executed: true,
            dry_run: false,
            confirm: true,
            mode: mode_norm,
            automation_id: Some(final_action_id.clone()),
            destination_monitor_ids: resolved_ids,
            mapped_monitors: mapped_monitors.clone(),
            planned_requests,
            summary: format!(
                "Executed IT Automation '{final_action_id}' and mapped it to {} monitor(s): {}.",
                mapped_monitors.len(),
                mapped_monitors.join(", ")
            ),
            warnings,
        })
    }

    /// Unmaps an IT Automation `automation_id` from any referencing monitors (or explicit
    /// `monitor_ids`) via `GET -> merge -> PUT /monitors/{id}` and deletes it via
    /// `DELETE /it_automation/{id}`. Strictly performs ZERO writes unless
    /// `dry_run == Some(false) && confirm == Some(true)`.
    pub async fn delete_it_automation(
        &self,
        automation_id: &str,
        monitor_ids: &[String],
        dry_run: Option<bool>,
        confirm: Option<bool>,
    ) -> Result<ItAutomationApplyResult, AppError> {
        let aid = automation_id.trim();
        if aid.is_empty() {
            return Err(AppError::InvalidArgument(
                "automation_id cannot be empty.".to_string(),
            ));
        }

        let dry_run_flag = dry_run.unwrap_or(true);
        let confirm_flag = confirm.unwrap_or(false);
        let should_execute = !dry_run_flag && confirm_flag;

        let cached_cfgs = self
            .client()
            .get_monitors_metadata_cached()
            .await
            .unwrap_or_default();
        let cfg_by_id: HashMap<String, RawMonitorConfig> = cached_cfgs
            .into_iter()
            .map(|c| (c.monitor_id.clone(), c))
            .collect();

        let mut unmap_ids: Vec<String> = Vec::new();
        if !monitor_ids.is_empty() {
            let (monitors, _, _) = self.load_enriched_monitors_cached(false).await?;
            for raw in monitor_ids {
                let t = raw.trim();
                if t.is_empty() {
                    continue;
                }
                let mid = find_monitor(&monitors, t)
                    .map(|m| m.monitor_id.clone())
                    .unwrap_or_else(|_| t.to_string());
                if !unmap_ids.contains(&mid) {
                    unmap_ids.push(mid);
                }
            }
        } else {
            for (mid, cfg) in &cfg_by_id {
                if cfg.extract_action_ids().iter().any(|id| id == aid) && !unmap_ids.contains(mid) {
                    unmap_ids.push(mid.clone());
                }
            }
            let mut w = Vec::new();
            for raw_auto in fetch_it_automations(self.client(), self.rca_endpoints(), &mut w).await
            {
                if raw_auto.action_id == aid {
                    for mid in raw_auto.monitors {
                        let t = mid.trim().to_string();
                        if !t.is_empty() && !unmap_ids.contains(&t) {
                            unmap_ids.push(t);
                        }
                    }
                }
            }
        }

        let delete_path = format!(
            "{}/{}",
            self.rca_endpoints()
                .it_automation_path()
                .trim_end_matches('/'),
            aid
        );

        let mut planned_requests = Vec::new();
        for mid in &unmap_ids {
            let base_map = cfg_by_id
                .get(mid)
                .and_then(|c| serde_json::to_value(c).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            let put_body = build_merged_monitor_put_payload(base_map, None, Some(aid));
            planned_requests.push(PlannedWriteRequest {
                method: "PUT".to_string(),
                path: format!("/monitors/{mid}"),
                body: put_body,
                description: format!("Unmap automation '{aid}' from monitor {mid}"),
            });
        }
        planned_requests.push(PlannedWriteRequest {
            method: "DELETE".to_string(),
            path: delete_path.clone(),
            body: Value::Null,
            description: format!("Delete IT Automation '{aid}'"),
        });

        if !should_execute {
            return Ok(ItAutomationApplyResult {
                executed: false,
                dry_run: dry_run_flag,
                confirm: confirm_flag,
                mode: "delete".to_string(),
                automation_id: Some(aid.to_string()),
                destination_monitor_ids: unmap_ids,
                mapped_monitors: Vec::new(),
                planned_requests,
                summary: "DRY RUN ONLY (executed=false): unmap + DELETE planned. Pass dry_run=false and confirm=true (or CLI --confirm) to execute.".to_string(),
                warnings: vec![
                    "No changes were made. Pass --confirm to execute unmap and delete.".to_string(),
                ],
            });
        }

        let mut warnings = Vec::new();
        let mut unmapped = Vec::new();
        for mid in &unmap_ids {
            let base_map = match self
                .client()
                .get::<Value>(&format!("/monitors/{mid}"))
                .await
            {
                Ok(Value::Object(map)) => map,
                Ok(_) => cfg_by_id
                    .get(mid)
                    .and_then(|c| serde_json::to_value(c).ok())
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default(),
                Err(err) => {
                    warnings.push(format!(
                        "Could not refresh /monitors/{mid} before unmap PUT ({err}); using cached config."
                    ));
                    cfg_by_id
                        .get(mid)
                        .and_then(|c| serde_json::to_value(c).ok())
                        .and_then(|v| v.as_object().cloned())
                        .unwrap_or_default()
                }
            };
            let put_body = build_merged_monitor_put_payload(base_map, None, Some(aid));
            let _: Value = self
                .client()
                .put_json(&format!("/monitors/{mid}"), &put_body)
                .await?;
            unmapped.push(mid.clone());
        }

        let _: Value = self.client().delete_json(&delete_path).await?;

        Ok(ItAutomationApplyResult {
            executed: true,
            dry_run: false,
            confirm: true,
            mode: "delete".to_string(),
            automation_id: Some(aid.to_string()),
            destination_monitor_ids: unmap_ids,
            mapped_monitors: unmapped.clone(),
            planned_requests,
            summary: format!(
                "Unmapped IT Automation '{aid}' from {} monitor(s) and deleted '{aid}'.",
                unmapped.len()
            ),
            warnings,
        })
    }

    /// Master parallel RCA orchestrator executing all 6 subtasks for a target monitor:
    /// 1) Loads monitor + runs Subtask 1 (`get_dependency_impact`), reusing the 45s TTL cache
    /// 2) Fans out Subtasks 2, 3, 4, 5, and 6 concurrently via `tokio::join!`
    pub async fn run_full_rca(
        &self,
        monitor_id: &str,
        days: Option<u32>,
        activity_hours: Option<u32>,
        refresh: Option<bool>,
    ) -> Result<FullRcaReport, AppError> {
        let days_clamped = days.unwrap_or(30).clamp(30, 90);
        let hours_clamped = activity_hours.unwrap_or(24).clamp(1, 720);
        let force_refresh = refresh.unwrap_or(false);
        if force_refresh {
            self.invalidate_cache().await;
        }

        let (monitors, cache_hit, fetched_at) =
            self.load_enriched_monitors_cached(force_refresh).await?;
        let target = find_monitor(&monitors, monitor_id)?.clone();

        let mut warnings = Vec::new();
        let dep_res = self
            .get_dependency_impact(&target.monitor_id, Some("auto"), Some(false))
            .await;
        let dependency_impact = match dep_res {
            Ok(dep) => {
                warnings.extend(dep.warnings.clone());
                Some(dep)
            }
            Err(err) => {
                warnings.push(format!("dependency_impact failed: {err}"));
                None
            }
        };

        let discovered_deps: Vec<String> = dependency_impact
            .as_ref()
            .map(|d| {
                d.dependent_monitors
                    .iter()
                    .map(|m| m.monitor_id.clone())
                    .collect()
            })
            .unwrap_or_default();

        let (outages_res, alerting_res, activity_res, maint_res, auto_res) = tokio::join!(
            self.analyze_outage_patterns(
                &target.monitor_id,
                &discovered_deps,
                Some(days_clamped),
                Some(false),
                Some(false),
            ),
            self.audit_alerting_config(Some(&target.monitor_id), Some(days_clamped), Some(false)),
            self.analyze_activity_changes(&target.monitor_id, Some(hours_clamped), Some(false)),
            self.audit_maintenance(Some(&target.monitor_id), Some(days_clamped), Some(false)),
            self.audit_it_automations(&target.monitor_id, Some(false)),
        );

        let outage_patterns = match outages_res {
            Ok(v) => {
                warnings.extend(v.warnings.clone());
                Some(v)
            }
            Err(err) => {
                warnings.push(format!("outage_patterns failed: {err}"));
                None
            }
        };
        let alerting_audit = match alerting_res {
            Ok(v) => {
                warnings.extend(v.warnings.clone());
                Some(v)
            }
            Err(err) => {
                warnings.push(format!("alerting_audit failed: {err}"));
                None
            }
        };
        let activity_attribution = match activity_res {
            Ok(v) => {
                warnings.extend(v.warnings.clone());
                Some(v)
            }
            Err(err) => {
                warnings.push(format!("activity_attribution failed: {err}"));
                None
            }
        };
        let maintenance_audit = match maint_res {
            Ok(v) => {
                warnings.extend(v.warnings.clone());
                Some(v)
            }
            Err(err) => {
                warnings.push(format!("maintenance_audit failed: {err}"));
                None
            }
        };
        let automation_audit = match auto_res {
            Ok(v) => {
                warnings.extend(v.warnings.clone());
                Some(v)
            }
            Err(err) => {
                warnings.push(format!("automation_audit failed: {err}"));
                None
            }
        };

        let warnings = dedup_strings_preserve_order(warnings);
        let (executive_summary, recommended_next_actions) = synthesize_full_rca_summary(
            &target,
            dependency_impact.as_ref(),
            outage_patterns.as_ref(),
            alerting_audit.as_ref(),
            activity_attribution.as_ref(),
            maintenance_audit.as_ref(),
            automation_audit.as_ref(),
        );

        Ok(FullRcaReport {
            monitor: target,
            days: days_clamped,
            activity_hours: hours_clamped,
            dependency_impact,
            outage_patterns,
            alerting_audit,
            activity_attribution,
            maintenance_audit,
            automation_audit,
            executive_summary,
            recommended_next_actions,
            warnings,
            cache_hit,
            fetched_at: fetched_at.to_rfc3339(),
        })
    }
}

fn automation_status_label(status: &Value, is_enabled: Option<bool>) -> String {
    if is_enabled == Some(false) {
        return "Disabled".to_string();
    }
    match status {
        Value::String(s) if !s.trim().is_empty() => s.trim().to_string(),
        Value::Number(n) => match n.as_i64() {
            Some(0) => "Active".to_string(),
            Some(1) => "Active".to_string(),
            Some(5) => "Suspended".to_string(),
            _ => n.to_string(),
        },
        _ => "Active".to_string(),
    }
}

fn extract_created_action_id(val: &Value) -> Option<String> {
    if let Value::Object(map) = val {
        for key in ["action_id", "automation_id", "id"] {
            if let Some(v) = map.get(key) {
                match v {
                    Value::String(s) if !s.trim().is_empty() => return Some(s.trim().to_string()),
                    Value::Number(n) => return Some(n.to_string()),
                    _ => {}
                }
            }
        }
    }
    None
}

/// Builds a full `PUT /monitors/{id}` payload preserving all required monitor configuration
/// fields from `base_obj`, stripping read-only metadata, and adding or removing `action_id`
/// in `action_ids`.
fn build_merged_monitor_put_payload(
    mut obj: Map<String, Value>,
    add_action_id: Option<&str>,
    remove_action_id: Option<&str>,
) -> Value {
    for readonly in [
        "monitor_id",
        "created_time",
        "last_updated_time",
        "last_polled_time",
        "status",
    ] {
        obj.remove(readonly);
    }

    let mut entries: Vec<Value> = match obj.remove("action_ids") {
        Some(Value::Array(arr)) => arr,
        _ => Vec::new(),
    };

    let item_matches = |v: &Value, target_id: &str| -> bool {
        match v {
            Value::String(s) => s.trim() == target_id,
            Value::Number(n) => n.to_string() == target_id,
            Value::Object(m) => ["action_id", "automation_id", "id"].iter().any(|k| {
                m.get(*k).is_some_and(|val| match val {
                    Value::String(s) => s.trim() == target_id,
                    Value::Number(n) => n.to_string() == target_id,
                    _ => false,
                })
            }),
            _ => false,
        }
    };

    if let Some(rem) = remove_action_id {
        entries.retain(|v| !item_matches(v, rem));
    }

    if let Some(add) = add_action_id {
        let already = entries.iter().any(|v| item_matches(v, add));
        if !already {
            entries.push(json!({
                "action_id": add,
                "alert_type": 0
            }));
        }
        obj.insert("perform_automation".to_string(), Value::Bool(true));
    } else if remove_action_id.is_some() && entries.is_empty() {
        obj.insert("perform_automation".to_string(), Value::Bool(false));
    }

    if entries.is_empty() {
        // Site24x7 rejects `"action_ids": []` on PUT /monitors/{id} with error_code 1002.
        obj.remove("action_ids");
    } else {
        obj.insert("action_ids".to_string(), Value::Array(entries));
    }
    obj.retain(|_, v| !v.is_null());
    Value::Object(obj)
}

fn resolve_action_type_code(raw: &str) -> Result<u64, AppError> {
    let trimmed = raw.trim();
    if let Ok(code) = trimmed.parse::<u64>() {
        return Ok(code);
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "webhook"
        | "url"
        | "invoke_url"
        | "invoke url"
        | "invoke url / webhook"
        | "invoke rest api / webhook"
        | "rest_api"
        | "restapi"
        | "http"
        | "mark as maintenance / config webhook" => Ok(1),
        "script" | "server_script" | "server script" | "server script execution" => Ok(2),
        "service" | "service_restart" | "service / process restart" => Ok(3),
        "maintenance" | "mark_maintenance" | "mark as maintenance" => Ok(10),
        "aws" | "aws_ec2" | "aws ec2" | "aws ec2 / cloud management" => Ok(15),
        "azure" | "azure_vm" | "azure vm" | "azure vm management" => Ok(20),
        _ if lower.contains("webhook")
            || lower.contains("invoke url")
            || lower.contains("rest api") =>
        {
            Ok(1)
        }
        _ if lower.contains("script") => Ok(2),
        _ if lower.contains("service") => Ok(3),
        _ if lower.contains("azure") => Ok(20),
        _ if lower.contains("aws") || lower.contains("ec2") => Ok(15),
        _ => Err(AppError::InvalidArgument(format!(
            "Unknown action_type '{raw}'. Expected integer (e.g. 1 for URL/Webhook, 2 for Server Script, 3 for Service Restart) or alias ('webhook', 'script', 'service', 'maintenance', 'aws', 'azure')."
        ))),
    }
}

fn normalize_http_action_method(val: &Value) -> Value {
    match val {
        Value::String(s) => {
            let upper = s.trim().to_ascii_uppercase();
            let norm = match upper.as_str() {
                "POST" | "P" => "P",
                "GET" | "G" => "G",
                "PUT" | "U" => "U",
                "DELETE" | "D" => "D",
                "PATCH" | "PA" => "PA",
                other => other,
            };
            Value::String(norm.to_string())
        }
        other => other.clone(),
    }
}

fn build_it_automation_create_payload(
    name: &str,
    action_type: &str,
    config: Option<&Value>,
) -> Result<Value, AppError> {
    let mut obj = Map::new();
    match config {
        None | Some(Value::Null) => {}
        Some(Value::Object(cfg_map)) => {
            for (k, v) in cfg_map {
                obj.insert(k.clone(), v.clone());
            }
        }
        Some(Value::String(raw_cfg)) => {
            let trimmed = raw_cfg.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("null") {
                let parsed: Value = serde_json::from_str(trimmed).map_err(|e| {
                    AppError::InvalidArgument(format!(
                        "Invalid JSON in config for mode='create': {e}"
                    ))
                })?;
                let Value::Object(cfg_map) = parsed else {
                    return Err(AppError::InvalidArgument(
                        "config must be a JSON object when mode is 'create'.".to_string(),
                    ));
                };
                for (k, v) in cfg_map {
                    obj.insert(k, v);
                }
            }
        }
        Some(_) => {
            return Err(AppError::InvalidArgument(
                "config must be a JSON object when mode is 'create'.".to_string(),
            ));
        }
    }

    // Resolve action_type to Site24x7 integer code (prefer explicit integer/string in config or arg).
    let action_code = match obj.remove("action_type") {
        Some(Value::Number(n)) => n.as_u64().ok_or_else(|| {
            AppError::InvalidArgument("action_type in config must be a positive integer.".into())
        })?,
        Some(Value::String(s)) if !s.trim().is_empty() => resolve_action_type_code(&s)?,
        _ => resolve_action_type_code(action_type)?,
    };

    // Normalize common user/CLI field aliases into Site24x7 v2.0 POST /it_automation schema.
    if let Some(url_val) = obj.remove("url") {
        obj.entry("action_url".to_string()).or_insert(url_val);
    }
    if let Some(m_val) = obj.remove("http_method").or_else(|| obj.remove("method")) {
        obj.entry("action_method".to_string())
            .or_insert_with(|| normalize_http_action_method(&m_val));
    } else if let Some(existing_m) = obj.get("action_method").cloned() {
        obj.insert(
            "action_method".to_string(),
            normalize_http_action_method(&existing_m),
        );
    }
    if let Some(t_val) = obj.remove("timeout") {
        obj.entry("action_timeout".to_string()).or_insert(t_val);
    }
    if let Some(existing_t) = obj.get("action_timeout").cloned()
        && let Value::String(ts) = existing_t
        && let Ok(parsed_secs) = ts.trim().parse::<u64>()
    {
        obj.insert("action_timeout".to_string(), json!(parsed_secs));
    }
    if let Some(custom) = obj.get("custom_parameters").cloned()
        && (custom.is_object() || custom.is_array())
    {
        obj.insert(
            "custom_parameters".to_string(),
            Value::String(custom.to_string()),
        );
        obj.entry("send_in_json_format".to_string())
            .or_insert(Value::Bool(true));
    }

    // Remove wrapper/non-IT-Automation keys and nulls so Site24x7 doesn't raise 1006.
    for extra in [
        "name",
        "monitor_id",
        "monitors",
        "destination_monitor_ids",
        "dry_run",
        "confirm",
    ] {
        obj.remove(extra);
    }
    obj.retain(|_, v| !v.is_null());

    obj.entry("action_name".to_string())
        .or_insert_with(|| Value::String(name.to_string()));
    obj.insert("action_type".to_string(), json!(action_code));

    if action_code == 1 {
        obj.entry("action_method".to_string())
            .or_insert_with(|| Value::String("P".to_string()));
        obj.entry("action_timeout".to_string())
            .or_insert_with(|| json!(15));
    }

    Ok(Value::Object(obj))
}

fn dedup_strings_preserve_order(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

fn synthesize_full_rca_summary(
    monitor: &MonitorRecord,
    deps: Option<&DependencyImpactSummary>,
    outages: Option<&OutagePatternAnalysis>,
    alerting: Option<&AlertingAuditReport>,
    activity: Option<&ActivityAttributionReport>,
    maintenance: Option<&MaintenanceAuditReport>,
    automation: Option<&ItAutomationAuditReport>,
) -> (String, Vec<String>) {
    let mut parts = Vec::new();
    let mut next_actions = Vec::new();

    parts.push(format!(
        "{} ({}, {}) is currently {}",
        monitor.name,
        monitor.monitor_id,
        monitor.monitor_type,
        monitor.status.label()
    ));

    if let Some(d) = deps {
        parts.push(format!(
            "blast radius: {} dependent(s), {} unhealthy",
            d.blast_radius_count, d.affected_count
        ));
        if d.affected_count > 0 {
            let names: Vec<&str> = d
                .affected_monitors
                .iter()
                .take(3)
                .map(|m| m.monitor_name.as_str())
                .collect();
            next_actions.push(format!(
                "Triage {} impacted dependent monitor(s): {}",
                d.affected_count,
                names.join(", ")
            ));
        }
    }

    if let Some(o) = outages {
        parts.push(format!("outages ({}d): {}", o.days, o.probable_root_cause));
        if !o.flapping_episodes.is_empty() {
            next_actions.push(
                "Stabilize flapping checks (inspect poll_count / threshold hysteresis and upstream saturation)."
                    .to_string(),
            );
        }
    }

    if let Some(act) = activity {
        parts.push(format!(
            "attribution: {} (confidence: {})",
            act.attribution, act.confidence
        ));
        match act.attribution {
            ChangeAttribution::InternalOurEnd | ChangeAttribution::BothInternalAndExternal => {
                next_actions.push(format!(
                    "Review correlated Site24x7 Audit Log config changes on {} within ±60m of incident.",
                    monitor.monitor_id
                ));
            }
            ChangeAttribution::ExternalEnd => {
                next_actions.push(
                    "Coordinate with infra/cloud owners on correlated external event(s)."
                        .to_string(),
                );
            }
            ChangeAttribution::NoCorrelatedChange => {}
        }
    }

    if let Some(a) = alerting {
        let total_findings = a.critical_count + a.high_count + a.medium_count + a.low_count;
        if total_findings > 0 {
            parts.push(format!(
                "alerting: {total_findings} finding(s) ({} critical, {} high)",
                a.critical_count, a.high_count
            ));
        }
        for gap in a.gaps.iter().take(2) {
            next_actions.push(format!(
                "Alerting gap ({}): {}",
                gap.category, gap.remediation
            ));
        }
        for mis in a.misconfigurations.iter().take(2) {
            next_actions.push(format!(
                "Fix threshold '{}' on profile {}: {}",
                mis.field, mis.profile_name, mis.recommendation
            ));
        }
    }

    if let Some(m) = maintenance {
        if !m.suppressed_outages.is_empty() || m.unscheduled_recurring_outages > 0 {
            parts.push(format!(
                "maintenance: {} suppressed overlap(s), {} unscheduled recurring outage(s)",
                m.suppressed_outages.len(),
                m.unscheduled_recurring_outages
            ));
        }
        for rec in m.recommendations.iter().take(2) {
            next_actions.push(format!("Maintenance {}: {}", rec.action, rec.rationale));
        }
    }

    if let Some(auto) = automation {
        parts.push(format!(
            "IT automation: {} available, {} unmapped org, {} KB missing",
            auto.available_automations.len(),
            auto.unmapped_automations.len(),
            auto.recommended_missing_from_kb.len()
        ));
        if !auto.recommended_missing_from_kb.is_empty()
            || auto
                .available_automations
                .iter()
                .any(|a| !a.mapped_to_target)
        {
            next_actions.push(auto.remediation_hint.clone());
        }
    }

    if next_actions.is_empty() {
        next_actions.push(format!(
            "No urgent configuration gaps found for {}; continue standard monitoring.",
            monitor.monitor_id
        ));
    }

    (parts.join(" | "), next_actions)
}
