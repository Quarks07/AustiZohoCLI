use std::collections::HashMap;
use std::str::FromStr;

use chrono::Local;
use serde_json::Value;

use crate::api::endpoints::Site24x7Service;
use crate::api::models::{RawOutageReportData, ReportPeriod};
use crate::api::phase1_models::{
    AnomalyCountSummary, AnomalyInsightsReport, AnomalyItemRecord, AnomalyListReport,
    AnomalySettingRecord, BrandReputationItemRecord, BrandReputationReport, BusyHourBucketRecord,
    BusyHoursReport, ConfigRuleRecord, DashboardViewRecord, DefacementItemRecord, DefacementReport,
    FleetStatusCountsReport, ItAutomationLogRecord, MonitorNoteRecord,
    MonitorTypeStatusCountRecord, NativeMonitorRcaReport, OrgContextReport,
    PerformanceRankingsComposite, ProblemDetailReport, ProblemSummary, ProblemsCompositeReport,
    ProblemsListReport, RankedPerformanceItem, RankedPerformanceReport, RawAnomalyCountData,
    RawAnomalyReportData, RawBrandReputationData, RawBusyHoursData, RawDefacementReportData,
    RawFqdnReportData, RawMonitorRcaData, RawMonitorTypeStatusCountItem,
    RawMonitorsStatusCountData, RawProblemsData, RawRankedReportData, RawRblReportData,
    RawSlaExecutiveSummaryData, RawSlaSetting, RawSslCertReportData, RawTrendData, RblReport,
    SecurityPostureReport, SlaExecutiveComposite, SlaExecutiveSummaryReport, SlaMonitorRow,
    SlaSettingRecord, SslCertSecurityRecord, SslSecurityReport, StatusDashboardRecord, TagRecord,
    TrendPointRecord, TrendReport, UserRecord,
};
use crate::error::AppError;

impl Site24x7Service {
    // -----------------------------------------------------------------------
    // 1. Problems & Native Monitor RCA
    // -----------------------------------------------------------------------

    /// Lists AIOps Problems (`GET /problems?period=...`).
    pub async fn get_problems(
        &self,
        period: Option<ReportPeriod>,
    ) -> Result<ProblemsListReport, AppError> {
        let p = period.unwrap_or(ReportPeriod::Last30Days);
        let path = format!("/problems?period={}", p.code());
        let raw: RawProblemsData = self.client().get(&path).await?;
        let problems: Vec<ProblemSummary> = raw
            .problems
            .into_iter()
            .map(|item| ProblemSummary {
                problem_id: item.problem_id,
                title: if item.problem_title.is_empty() {
                    "Untitled Problem".to_string()
                } else {
                    item.problem_title
                },
                status: item.problem_status.unwrap_or_else(|| "UNKNOWN".to_string()),
                rca_status: item.rca_status,
                issue_type: item.issue_type,
                smart_group_name: item.smart_group_name,
                start_time: item.start_time,
                end_time: item.end_time,
                description: item.description,
            })
            .collect();
        let total_count = raw
            .total_count
            .and_then(|c| usize::try_from(c).ok())
            .unwrap_or(problems.len());
        Ok(ProblemsListReport {
            period: p.to_string(),
            total_count,
            problems,
        })
    }

    /// Fetches native Site24x7 outage RCA (`GET /monitors/rca/{id}?downtime=...`).
    ///
    /// When `downtime` is omitted, looks up the most recent outage timestamp from
    /// `/reports/outage/{id}` and gracefully returns `available: false` if no recent outage exists.
    pub async fn get_native_monitor_rca(
        &self,
        monitor_id_or_name: &str,
        downtime: Option<&str>,
        is_raw_data: bool,
    ) -> Result<NativeMonitorRcaReport, AppError> {
        let (monitor_id, monitor_name) = self.resolve_monitor_identity(monitor_id_or_name).await?;

        let resolved_downtime = match downtime.map(str::trim).filter(|s| !s.is_empty()) {
            Some(dt) => Some(dt.to_string()),
            None => {
                let outage_path = format!("/reports/outage/{monitor_id}?period=2");
                match self.client().get::<RawOutageReportData>(&outage_path).await {
                    Ok(outage_data) => outage_data
                        .outages
                        .into_iter()
                        .map(|o| o.start_time)
                        .find(|s| !s.trim().is_empty()),
                    Err(_) => None,
                }
            }
        };

        let Some(dt) = resolved_downtime else {
            return Ok(NativeMonitorRcaReport {
                monitor_id,
                monitor_name,
                available: false,
                outage_id: None,
                downtime_start: None,
                downtime_end: None,
                down_duration: None,
                location_name: None,
                reason: None,
                target: None,
                location_rca_details: Value::Null,
                network_diagnostics: Value::Null,
                note: Some(
                    "No recent outage timestamp found for /monitors/rca; pass --downtime to inspect an older outage."
                        .to_string(),
                ),
            });
        };

        let encoded_dt: String = url::form_urlencoded::byte_serialize(dt.as_bytes()).collect();
        let path =
            format!("/monitors/rca/{monitor_id}?downtime={encoded_dt}&is_raw_data={is_raw_data}");
        match self.client().get::<RawMonitorRcaData>(&path).await {
            Ok(raw) => {
                let network_diagnostics = if raw.dig_output.is_null() && raw.mtr_net_path.is_null()
                {
                    Value::Null
                } else {
                    serde_json::json!({
                        "dig_output": raw.dig_output,
                        "mtr_net_path": raw.mtr_net_path,
                    })
                };
                Ok(NativeMonitorRcaReport {
                    monitor_id,
                    monitor_name: raw.display_name.unwrap_or(monitor_name),
                    available: true,
                    outage_id: raw.outage_id,
                    downtime_start: raw.downtime_start.or(Some(dt)),
                    downtime_end: raw.downtime_end,
                    down_duration: raw.down_duration,
                    location_name: raw.location_name,
                    reason: raw.reason,
                    target: raw.website.or(raw.domain_name),
                    location_rca_details: raw.location_rca_details,
                    network_diagnostics,
                    note: None,
                })
            }
            Err(err) if is_empty_notes_or_not_found(&err) => Ok(NativeMonitorRcaReport {
                monitor_id,
                monitor_name,
                available: false,
                outage_id: None,
                downtime_start: Some(dt),
                downtime_end: None,
                down_duration: None,
                location_name: None,
                reason: None,
                target: None,
                location_rca_details: Value::Null,
                network_diagnostics: Value::Null,
                note: Some(
                    "No native Site24x7 RCA report available for that downtime.".to_string(),
                ),
            }),
            Err(err) => Err(err),
        }
    }

    /// Composite problems + optional problem detail/causal paths + optional native monitor RCA.
    pub async fn inspect_problems(
        &self,
        period: Option<ReportPeriod>,
        problem_id: Option<&str>,
        monitor_id_or_name: Option<&str>,
        downtime: Option<&str>,
    ) -> Result<ProblemsCompositeReport, AppError> {
        let p = period.unwrap_or(ReportPeriod::Last30Days);
        let mut warnings = Vec::new();

        let problems_fut = self.get_problems(Some(p));
        let detail_fut = async {
            if let Some(pid) = problem_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(self.get_problem_detail(pid).await)
            } else {
                None
            }
        };
        let native_fut = async {
            if let Some(mid) = monitor_id_or_name.map(str::trim).filter(|s| !s.is_empty()) {
                Some(self.get_native_monitor_rca(mid, downtime, false).await)
            } else {
                None
            }
        };

        let (problems_res, detail_opt, native_opt) =
            tokio::join!(problems_fut, detail_fut, native_fut);

        let problems_list = match problems_res {
            Ok(list) => list,
            Err(err) => {
                warnings.push(format!("problems list unavailable: {err}"));
                ProblemsListReport {
                    period: p.to_string(),
                    total_count: 0,
                    problems: Vec::new(),
                }
            }
        };

        let problem_detail = match detail_opt {
            Some(Ok(d)) => Some(d),
            Some(Err(err)) => {
                warnings.push(format!("problem detail unavailable: {err}"));
                None
            }
            None => None,
        };

        let native_monitor_rca = match native_opt {
            Some(Ok(r)) => Some(r),
            Some(Err(err)) => {
                warnings.push(format!("native monitor RCA unavailable: {err}"));
                None
            }
            None => None,
        };

        Ok(ProblemsCompositeReport {
            period: problems_list.period,
            total_count: problems_list.total_count,
            problems: problems_list.problems,
            problem_detail,
            native_monitor_rca,
            warnings,
        })
    }

    pub async fn get_problem_detail(
        &self,
        problem_id: &str,
    ) -> Result<ProblemDetailReport, AppError> {
        let path = format!("/problems/{problem_id}");
        let raw: crate::api::phase1_models::RawProblemItem = self.client().get(&path).await?;
        let mut warnings = Vec::new();
        let start_time = raw.start_time.clone();
        let problem = ProblemSummary {
            problem_id: if raw.problem_id.is_empty() {
                problem_id.to_string()
            } else {
                raw.problem_id
            },
            title: if raw.problem_title.is_empty() {
                "Untitled Problem".to_string()
            } else {
                raw.problem_title
            },
            status: raw.problem_status.unwrap_or_else(|| "UNKNOWN".to_string()),
            rca_status: raw.rca_status,
            issue_type: raw.issue_type,
            smart_group_name: raw.smart_group_name,
            start_time: start_time.clone(),
            end_time: raw.end_time,
            description: raw.description,
        };

        let causal_paths = if let Some(st) = start_time.as_deref() {
            let encoded: String = url::form_urlencoded::byte_serialize(st.as_bytes()).collect();
            let cp_path = format!("/problems/{problem_id}/causal_paths?start_time={encoded}");
            match self.client().get::<Vec<Value>>(&cp_path).await {
                Ok(v) => v,
                Err(err) => {
                    warnings.push(format!("causal_paths unavailable: {err}"));
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        Ok(ProblemDetailReport {
            problem,
            causal_paths,
            native_monitor_rca: None,
            warnings,
        })
    }

    // -----------------------------------------------------------------------
    // 2. Anomalies
    // -----------------------------------------------------------------------

    /// Lists anomaly detection settings (`GET /anomaly_settings`).
    pub async fn get_anomaly_settings(&self) -> Result<Vec<AnomalySettingRecord>, AppError> {
        self.client().get("/anomaly_settings").await
    }

    /// Lists anomaly summary counts (`GET /reports/anomaly/count?period=...`).
    pub async fn get_anomaly_count(
        &self,
        period: Option<ReportPeriod>,
    ) -> Result<AnomalyCountSummary, AppError> {
        let p = period.unwrap_or(ReportPeriod::Last7Days);
        let path = format!("/reports/anomaly/count?period={}", p.code());
        let raw: RawAnomalyCountData = self.client().get(&path).await?;
        let likely_count = raw
            .likely
            .count
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        let confirmed_count = raw
            .confirmed
            .count
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        let info_count = raw
            .info
            .count
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        Ok(AnomalyCountSummary {
            period: p.to_string(),
            likely_count,
            confirmed_count,
            info_count,
            total_anomalies: likely_count + confirmed_count + info_count,
        })
    }

    /// Lists anomaly events/summaries (`GET /reports/anomaly?period=...`).
    pub async fn get_anomaly_report(
        &self,
        period: Option<ReportPeriod>,
    ) -> Result<AnomalyListReport, AppError> {
        let p = period.unwrap_or(ReportPeriod::Last7Days);
        let path = format!("/reports/anomaly?period={}", p.code());
        let raw: RawAnomalyReportData = self.client().get(&path).await?;

        let mut items = Vec::new();
        for entry in raw
            .anomaly_summary
            .monitors
            .into_iter()
            .chain(raw.monthly_anomaly_data)
        {
            if let Some(item) = parse_anomaly_item(&entry) {
                items.push(item);
            }
        }
        let total_items = items.len();
        Ok(AnomalyListReport {
            period: p.to_string(),
            total_items,
            items,
            monitor_group_anomalies: raw.anomaly_summary.monitor_groups,
        })
    }

    /// Parallel fan-out across anomaly report, anomaly counts, and anomaly settings.
    pub async fn get_anomaly_insights(
        &self,
        period: Option<ReportPeriod>,
    ) -> Result<AnomalyInsightsReport, AppError> {
        let p = period.unwrap_or(ReportPeriod::Last7Days);
        let mut warnings = Vec::new();
        let (list_res, count_res, settings_res) = tokio::join!(
            self.get_anomaly_report(Some(p)),
            self.get_anomaly_count(Some(p)),
            self.get_anomaly_settings(),
        );

        let list = match list_res {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("anomaly report unavailable: {err}"));
                AnomalyListReport {
                    period: p.to_string(),
                    total_items: 0,
                    items: Vec::new(),
                    monitor_group_anomalies: Vec::new(),
                }
            }
        };
        let counts = match count_res {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("anomaly count unavailable: {err}"));
                AnomalyCountSummary {
                    period: p.to_string(),
                    likely_count: 0,
                    confirmed_count: 0,
                    info_count: 0,
                    total_anomalies: list.total_items,
                }
            }
        };
        let settings = match settings_res {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("anomaly settings unavailable: {err}"));
                Vec::new()
            }
        };

        Ok(AnomalyInsightsReport {
            period: p.to_string(),
            total_anomalies: counts.total_anomalies.max(list.total_items),
            counts,
            items: list.items,
            settings,
            warnings,
        })
    }

    // -----------------------------------------------------------------------
    // 3. Security Posture
    // -----------------------------------------------------------------------

    /// Parallel fetch of `/reports/ssl_cert/all` and `/reports/fqdn/ssl_domain_reports`.
    pub async fn get_ssl_cert_report(
        &self,
        days_to_expiry: Option<u32>,
    ) -> Result<SslSecurityReport, AppError> {
        let fqdn_path = match days_to_expiry {
            Some(days) => format!("/reports/fqdn/ssl_domain_reports?days_to_expiry={days}"),
            None => "/reports/fqdn/ssl_domain_reports".to_string(),
        };
        let (ssl_res, fqdn_res) = tokio::join!(
            self.client()
                .get::<RawSslCertReportData>("/reports/ssl_cert/all"),
            self.client().get::<RawFqdnReportData>(&fqdn_path),
        );

        let mut warnings = Vec::new();
        let ssl_data = match ssl_res {
            Ok(d) => d,
            Err(err) => {
                warnings.push(format!("ssl_cert/all unavailable: {err}"));
                RawSslCertReportData::default()
            }
        };
        let fqdn_data = match fqdn_res {
            Ok(d) => d,
            Err(err) => {
                warnings.push(format!("fqdn/ssl_domain_reports unavailable: {err}"));
                RawFqdnReportData::default()
            }
        };

        let mut fqdn_by_host: HashMap<String, &crate::api::phase1_models::RawFqdnItem> =
            HashMap::new();
        for f in &fqdn_data.fqdn_details {
            fqdn_by_host.insert(f.name.to_ascii_lowercase(), f);
            let stripped = f
                .name
                .trim_start_matches("SSL - ")
                .trim_start_matches("SSL-")
                .trim()
                .to_ascii_lowercase();
            fqdn_by_host.insert(stripped, f);
        }

        let expiry_threshold = days_to_expiry.unwrap_or(30) as i64;
        let mut items = Vec::new();
        let mut seen_hosts = std::collections::HashSet::new();

        for cert in ssl_data.ssl_cert_report {
            let key = cert.host_name.to_ascii_lowercase();
            seen_hosts.insert(key.clone());
            let fqdn_match = fqdn_by_host.get(&key).copied();
            let ssl_days = cert
                .expire
                .or_else(|| fqdn_match.and_then(|f| f.ssl_expiry_days));
            let domain_days = fqdn_match.and_then(|f| f.domain_expiry_days);
            let vulns = cert.vuln.unwrap_or(0);
            let status_label = match cert.status {
                Some(1) => "Up",
                Some(0) => "Down",
                Some(2) => "Trouble",
                Some(3) => "Critical",
                _ => "Unknown",
            }
            .to_string();

            items.push(SslCertSecurityRecord {
                monitor_or_host: cert.host_name,
                grade: cert.grade,
                ssl_expiry_days: ssl_days,
                domain_expiry_days: domain_days,
                expiry_date: cert.expiry_date,
                vulnerabilities: vulns,
                status_label,
            });
        }

        for fq in fqdn_data.fqdn_details {
            let stripped = fq
                .name
                .trim_start_matches("SSL - ")
                .trim_start_matches("SSL-")
                .trim()
                .to_ascii_lowercase();
            if !seen_hosts.contains(&fq.name.to_ascii_lowercase())
                && !seen_hosts.contains(&stripped)
            {
                items.push(SslCertSecurityRecord {
                    monitor_or_host: fq.name,
                    grade: None,
                    ssl_expiry_days: fq.ssl_expiry_days,
                    domain_expiry_days: fq.domain_expiry_days,
                    expiry_date: None,
                    vulnerabilities: 0,
                    status_label: "Unknown".to_string(),
                });
            }
        }

        let expiring_soon_count = items
            .iter()
            .filter(|i| {
                i.ssl_expiry_days.is_some_and(|d| d <= expiry_threshold)
                    || i.domain_expiry_days.is_some_and(|d| d <= expiry_threshold)
            })
            .count();
        let weak_or_vulnerable_count = items
            .iter()
            .filter(|i| i.vulnerabilities > 0 || is_weak_ssl_grade(i.grade.as_deref()))
            .count();

        Ok(SslSecurityReport {
            total_items: items.len(),
            expiring_soon_count,
            weak_or_vulnerable_count,
            items,
            warnings,
        })
    }

    pub async fn get_website_defacement_report(&self) -> Result<DefacementReport, AppError> {
        let raw: RawDefacementReportData =
            self.client().get("/reports/website_defacement/all").await?;
        let items: Vec<DefacementItemRecord> = raw
            .website_defacement_report
            .into_iter()
            .map(|item| DefacementItemRecord {
                monitor_id: item.monitor_id,
                monitor_name: item.display_name,
                url: item.url,
                status_label: match item.status {
                    Some(1) => "Up",
                    Some(0) => "Down",
                    Some(2) => "Trouble",
                    Some(3) => "Critical",
                    _ => "Unknown",
                }
                .to_string(),
                links_count: item.links_count.unwrap_or(0),
                defaced_links_count: item.defaced_links_count.unwrap_or(0),
            })
            .collect();
        let total_links_count = extract_i64_field(&raw.report_details, "total_links_count")
            .unwrap_or_else(|| items.iter().map(|i| i.links_count).sum());
        let total_defaced_links_count =
            extract_i64_field(&raw.report_details, "total_defaced_links_count")
                .unwrap_or_else(|| items.iter().map(|i| i.defaced_links_count).sum());
        Ok(DefacementReport {
            monitor_count: items.len(),
            total_links_count,
            total_defaced_links_count,
            items,
        })
    }

    pub async fn get_rbl_report(&self) -> Result<RblReport, AppError> {
        let raw: RawRblReportData = self.client().get("/reports/rbl/all").await?;
        Ok(RblReport {
            total_domains: extract_i64_field(&raw.report_details, "totalDomains").unwrap_or(0),
            total_ips: extract_i64_field(&raw.report_details, "totalIps").unwrap_or(0),
            blacklisted_domain_count: extract_i64_field(&raw.report_details, "blDomainCount")
                .unwrap_or(0),
            blacklisted_ip_count: extract_i64_field(&raw.report_details, "blIpCount").unwrap_or(0),
            items: raw.rbl_ip_report,
        })
    }

    pub async fn get_brand_reputation_report(&self) -> Result<BrandReputationReport, AppError> {
        let raw: RawBrandReputationData =
            self.client().get("/reports/brand_reputation/all").await?;
        let items: Vec<BrandReputationItemRecord> = raw
            .brand_reputation_report
            .into_iter()
            .map(|item| {
                let clean = item.status.unwrap_or(true)
                    && !item.is_malware
                    && !item.is_phishing
                    && !item.is_unwanted_software;
                BrandReputationItemRecord {
                    url: item.url,
                    clean,
                    is_malware: item.is_malware,
                    is_phishing: item.is_phishing,
                    is_unwanted_software: item.is_unwanted_software,
                    threat_info: item.gsb_threat_info.filter(|s| !s.trim().is_empty()),
                }
            })
            .collect();
        Ok(BrandReputationReport {
            total_urls: items.len(),
            malware_count: extract_i64_field(&raw.report_details, "malware_count").unwrap_or(0),
            phishing_count: extract_i64_field(&raw.report_details, "phishing_count").unwrap_or(0),
            unwanted_software_count: extract_i64_field(
                &raw.report_details,
                "unwanted_software_count",
            )
            .unwrap_or(0),
            items,
        })
    }

    /// Parallel fan-out across all 5 Site24x7 security report endpoints via `tokio::join!`.
    pub async fn get_security_posture(
        &self,
        days_to_expiry: Option<u32>,
    ) -> Result<SecurityPostureReport, AppError> {
        let mut warnings = Vec::new();
        let (ssl_res, deface_res, rbl_res, brand_res) = tokio::join!(
            self.get_ssl_cert_report(days_to_expiry),
            self.get_website_defacement_report(),
            self.get_rbl_report(),
            self.get_brand_reputation_report(),
        );

        let ssl = match ssl_res {
            Ok(mut v) => {
                warnings.append(&mut v.warnings);
                v
            }
            Err(err) => {
                warnings.push(format!("ssl posture unavailable: {err}"));
                SslSecurityReport {
                    total_items: 0,
                    expiring_soon_count: 0,
                    weak_or_vulnerable_count: 0,
                    items: Vec::new(),
                    warnings: Vec::new(),
                }
            }
        };
        let defacement = match deface_res {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("website_defacement unavailable: {err}"));
                DefacementReport {
                    monitor_count: 0,
                    total_links_count: 0,
                    total_defaced_links_count: 0,
                    items: Vec::new(),
                }
            }
        };
        let rbl = match rbl_res {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("rbl report unavailable: {err}"));
                RblReport {
                    total_domains: 0,
                    total_ips: 0,
                    blacklisted_domain_count: 0,
                    blacklisted_ip_count: 0,
                    items: Vec::new(),
                }
            }
        };
        let brand_reputation = match brand_res {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("brand_reputation unavailable: {err}"));
                BrandReputationReport {
                    total_urls: 0,
                    malware_count: 0,
                    phishing_count: 0,
                    unwanted_software_count: 0,
                    items: Vec::new(),
                }
            }
        };

        let blacklisted_count = rbl.blacklisted_domain_count + rbl.blacklisted_ip_count;
        let reputation_threats_count = brand_reputation.malware_count
            + brand_reputation.phishing_count
            + brand_reputation.unwanted_software_count;

        let overall_risk_level = if defacement.total_defaced_links_count > 0
            || blacklisted_count > 0
            || reputation_threats_count > 0
        {
            "CRITICAL"
        } else if ssl.expiring_soon_count > 0 || ssl.weak_or_vulnerable_count > 0 {
            "WARNING"
        } else {
            "LOW"
        }
        .to_string();

        Ok(SecurityPostureReport {
            overall_risk_level,
            total_ssl_certs: ssl.total_items,
            expiring_soon_count: ssl.expiring_soon_count,
            weak_or_vulnerable_ssl_count: ssl.weak_or_vulnerable_count,
            total_defaced_links: defacement.total_defaced_links_count,
            blacklisted_count,
            reputation_threats_count,
            ssl,
            defacement,
            rbl,
            brand_reputation,
            warnings,
        })
    }

    // -----------------------------------------------------------------------
    // 4. Performance Rankings, Trends & Busy Hours
    // -----------------------------------------------------------------------

    pub async fn get_top_n_report(
        &self,
        monitor_type: &str,
        period: Option<ReportPeriod>,
        limit: usize,
    ) -> Result<RankedPerformanceReport, AppError> {
        let p = period.unwrap_or(ReportPeriod::Last24Hours);
        let mt = monitor_type.trim().to_ascii_uppercase();
        let clamped_limit = limit.clamp(1, 100);
        let path = format!(
            "/reports/top_n/{mt}?period={}&limit={clamped_limit}",
            p.code()
        );
        let raw: RawRankedReportData = self.client().get(&path).await?;
        Ok(build_ranked_report("top_n", &mt, p, clamped_limit, raw))
    }

    pub async fn get_bottom_n_report(
        &self,
        monitor_type: &str,
        period: Option<ReportPeriod>,
        limit: usize,
        group_id: Option<&str>,
    ) -> Result<RankedPerformanceReport, AppError> {
        let p = period.unwrap_or(ReportPeriod::Last24Hours);
        let mt = monitor_type.trim().to_ascii_uppercase();
        let clamped_limit = limit.clamp(1, 100);
        let mut path = format!(
            "/reports/bottom_n/{mt}?period={}&limit={clamped_limit}",
            p.code()
        );
        if let Some(gid) = group_id.map(str::trim).filter(|s| !s.is_empty()) {
            let resolved_gid = self.resolve_group_id_only(gid).await?;
            path.push_str(&format!("&group_id={resolved_gid}"));
        }
        let raw: RawRankedReportData = self.client().get(&path).await?;
        Ok(build_ranked_report("bottom_n", &mt, p, clamped_limit, raw))
    }

    pub async fn get_trend_report(
        &self,
        monitor_id_or_name: &str,
    ) -> Result<TrendReport, AppError> {
        let (monitor_id, fallback_name) = self.resolve_monitor_identity(monitor_id_or_name).await?;
        let path = format!("/reports/trend/{monitor_id}");
        let raw: RawTrendData = self.client().get(&path).await?;
        let resource_name = extract_str_field(&raw.info, "resource_name")
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_name);
        let attribute_name = extract_str_field(&raw.info, "attribute_name");
        let unit = extract_str_field(&raw.info, "unit");

        let points = raw
            .trend
            .into_iter()
            .map(|pt| TrendPointRecord {
                year: pt.year.unwrap_or(0),
                month: pt.month.unwrap_or(0),
                alarm_count: pt.alarm_count.unwrap_or(0),
                down_count: pt.down_count.unwrap_or(0),
                attribute_value: pt.attribute_value,
                availability_percentage: pt.availability_percentage,
            })
            .collect();

        Ok(TrendReport {
            monitor_id,
            monitor_name: resource_name,
            attribute_name,
            unit,
            points,
        })
    }

    pub async fn get_busy_hours_report(
        &self,
        monitor_id_or_name: &str,
        period: Option<ReportPeriod>,
        segment_type: Option<u32>,
    ) -> Result<BusyHoursReport, AppError> {
        let seg = segment_type.unwrap_or(1);
        if seg == 0 || seg > 3 {
            return Err(AppError::InvalidArgument(format!(
                "Invalid segment_type '{seg}': Site24x7 /reports/busy_hours rejects segment_type=0 (HTTP 400 error_code 1006). Use 1 (Hour of Day), 2 (Day of Week), or 3 (Day of Month)."
            )));
        }
        let p = period.unwrap_or(ReportPeriod::Last7Days);
        let (monitor_id, _) = self.resolve_monitor_identity(monitor_id_or_name).await?;
        let path = format!(
            "/reports/busy_hours/{monitor_id}?period={}&segment_type={seg}",
            p.code()
        );
        let raw: RawBusyHoursData = self.client().get(&path).await?;
        let segment_type_name =
            extract_str_field(&raw.info, "segment_type_name").unwrap_or_else(|| match seg {
                1 => "Hour of Day".to_string(),
                2 => "Day of Week".to_string(),
                _ => format!("Segment {seg}"),
            });
        let unit = extract_str_field(&raw.info, "unit");

        let buckets: Vec<BusyHourBucketRecord> = raw
            .busy_hours
            .into_iter()
            .map(|b| {
                let idx = b.period.unwrap_or(0);
                let label = if seg == 1 {
                    format!("{idx:02}:00")
                } else {
                    format!("{idx}")
                };
                BusyHourBucketRecord {
                    bucket: idx,
                    label,
                    value: b.value,
                }
            })
            .collect();
        let peak_bucket = buckets
            .iter()
            .filter(|b| b.value.is_some())
            .max_by(|a, b| {
                a.value
                    .unwrap_or(0.0)
                    .partial_cmp(&b.value.unwrap_or(0.0))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .cloned();

        Ok(BusyHoursReport {
            monitor_id,
            period: p.to_string(),
            segment_type: seg,
            segment_type_name,
            unit,
            peak_bucket,
            buckets,
        })
    }

    pub async fn get_performance_rankings(
        &self,
        monitor_id_or_name: Option<&str>,
        monitor_type: Option<&str>,
        period: Option<ReportPeriod>,
        limit: Option<usize>,
        segment_type: Option<u32>,
    ) -> Result<PerformanceRankingsComposite, AppError> {
        if let Some(st) = segment_type
            && (st == 0 || st > 3)
        {
            return Err(AppError::InvalidArgument(format!(
                "Invalid segment_type '{st}': Site24x7 /reports/busy_hours rejects segment_type=0. Use 1 (Hour of Day), 2, or 3."
            )));
        }
        let mut warnings = Vec::new();
        if let Some(mon) = monitor_id_or_name.map(str::trim).filter(|s| !s.is_empty()) {
            let (trend_res, busy_res) = tokio::join!(
                self.get_trend_report(mon),
                self.get_busy_hours_report(mon, period, segment_type),
            );
            let trend = match trend_res {
                Ok(v) => Some(v),
                Err(err) => {
                    warnings.push(format!("trend unavailable: {err}"));
                    None
                }
            };
            let busy_hours = match busy_res {
                Ok(v) => Some(v),
                Err(err) => {
                    warnings.push(format!("busy_hours unavailable: {err}"));
                    None
                }
            };
            return Ok(PerformanceRankingsComposite {
                mode: "monitor_trend_and_busy_hours".to_string(),
                top_n: None,
                bottom_n: None,
                trend,
                busy_hours,
                warnings,
            });
        }

        let mt = monitor_type.unwrap_or("URL");
        let lim = limit.unwrap_or(10).clamp(1, 100);
        let (top_res, bottom_res) = tokio::join!(
            self.get_top_n_report(mt, period, lim),
            self.get_bottom_n_report(mt, period, lim, None),
        );
        let top_n = match top_res {
            Ok(v) => Some(v),
            Err(err) => {
                warnings.push(format!("top_n unavailable: {err}"));
                None
            }
        };
        let bottom_n = match bottom_res {
            Ok(v) => Some(v),
            Err(err) => {
                warnings.push(format!("bottom_n unavailable: {err}"));
                None
            }
        };
        Ok(PerformanceRankingsComposite {
            mode: "fleet_top_and_bottom".to_string(),
            top_n,
            bottom_n,
            trend: None,
            busy_hours: None,
            warnings,
        })
    }

    // -----------------------------------------------------------------------
    // 5. Executive SLA & Fleet Counts
    // -----------------------------------------------------------------------

    pub async fn get_sla_settings(&self) -> Result<Vec<SlaSettingRecord>, AppError> {
        let raw: Vec<RawSlaSetting> = self.client().get("/sla_settings").await?;
        Ok(raw
            .into_iter()
            .map(|s| SlaSettingRecord {
                sla_id: s.sla_id,
                name: if s.sla_name.is_empty() {
                    "Unnamed SLA".to_string()
                } else {
                    s.sla_name
                },
                availability_target_pct: s.availability_sla,
                response_time_target_ms: s.response_time_sla,
            })
            .collect())
    }

    pub async fn get_sla_executive_summary(
        &self,
        group_id_or_name: &str,
        period: Option<ReportPeriod>,
    ) -> Result<SlaExecutiveSummaryReport, AppError> {
        let p = period.unwrap_or(ReportPeriod::Last7Days);
        let group_id = self.resolve_group_id_only(group_id_or_name).await?;
        let path = format!(
            "/reports/sla_reports/executive_summary/{group_id}?period={}",
            p.code()
        );
        let raw: RawSlaExecutiveSummaryData = self.client().get(&path).await?;
        let group_name =
            extract_str_field(&raw.info, "resource_name").unwrap_or_else(|| group_id.clone());
        let best_response_time_ms = raw
            .summary
            .get("best_response_time")
            .and_then(|v| v.get("time"))
            .and_then(value_to_f64);

        let items: Vec<SlaMonitorRow> = raw
            .sla_details
            .into_iter()
            .map(|row| {
                let avail_pct = value_to_f64(&row.availability)
                    .or_else(|| row.availability.get("availability").and_then(value_to_f64))
                    .or_else(|| row.availability.get("percentage").and_then(value_to_f64));
                let rt_ms = value_to_f64(&row.response_time)
                    .or_else(|| {
                        row.response_time
                            .get("response_time")
                            .and_then(value_to_f64)
                    })
                    .or_else(|| row.response_time.get("average").and_then(value_to_f64))
                    .or_else(|| row.response_time.get("time").and_then(value_to_f64));
                let avail_status = row
                    .availability
                    .get("status")
                    .or_else(|| row.availability.get("colour"))
                    .or_else(|| row.response_time.get("status"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "-")
                    .map(ToOwned::to_owned);
                SlaMonitorRow {
                    monitor_id: row.id,
                    name: row.name,
                    availability_pct: avail_pct,
                    response_time_ms: rt_ms,
                    availability_status: avail_status,
                }
            })
            .collect();

        Ok(SlaExecutiveSummaryReport {
            group_id,
            group_name,
            period: p.to_string(),
            best_response_time_ms,
            total_monitors: items.len(),
            items,
        })
    }

    pub async fn get_sla_executive_report(
        &self,
        group_id_or_name: Option<&str>,
        period: Option<ReportPeriod>,
    ) -> Result<SlaExecutiveComposite, AppError> {
        let p = period.unwrap_or(ReportPeriod::Last7Days);
        let mut warnings = Vec::new();
        let resolved_group = match group_id_or_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(g) => Some(g.to_string()),
            None => self
                .list_monitor_groups(Some(false))
                .await
                .ok()
                .and_then(|groups| groups.into_iter().next().map(|g| g.group_id)),
        };

        let (settings_res, summary_opt) = tokio::join!(self.get_sla_settings(), async {
            if let Some(ref gid) = resolved_group {
                Some(self.get_sla_executive_summary(gid, Some(p)).await)
            } else {
                None
            }
        });

        let sla_settings = match settings_res {
            Ok(v) => v,
            Err(err) => {
                warnings.push(format!("sla_settings unavailable: {err}"));
                Vec::new()
            }
        };
        let executive_summary = match summary_opt {
            Some(Ok(v)) => Some(v),
            Some(Err(err)) => {
                warnings.push(format!("sla executive_summary unavailable: {err}"));
                None
            }
            None => None,
        };

        Ok(SlaExecutiveComposite {
            period: p.to_string(),
            settings_count: sla_settings.len(),
            sla_settings,
            executive_summary,
            warnings,
        })
    }

    /// Parallel fetch of `/monitors/status/count` and `/monitor_types/status/count`.
    pub async fn get_fleet_status_counts(&self) -> Result<FleetStatusCountsReport, AppError> {
        let mut warnings = Vec::new();
        let (status_res, types_res) = tokio::join!(
            self.client()
                .get::<RawMonitorsStatusCountData>("/monitors/status/count"),
            self.client()
                .get::<Vec<RawMonitorTypeStatusCountItem>>("/monitor_types/status/count"),
        );

        let counts = status_res?;
        let by_type = match types_res {
            Ok(list) => list
                .into_iter()
                .map(|t| MonitorTypeStatusCountRecord {
                    monitor_type: t.monitor_type.clone(),
                    display_name: if t.monitor_type_name.is_empty() {
                        t.monitor_type
                    } else {
                        t.monitor_type_name
                    },
                    total: bucket_usize(t.total.count),
                    up: bucket_usize(t.up.count),
                    down: bucket_usize(t.down.count),
                    trouble: bucket_usize(t.trouble.count),
                    critical: bucket_usize(t.critical.count),
                    maintenance: bucket_usize(t.maintenance.count),
                    suspended: bucket_usize(t.suspended.count),
                    configuration_error: bucket_usize(t.configuration_error.count),
                })
                .collect(),
            Err(err) => {
                warnings.push(format!("monitor_types/status/count unavailable: {err}"));
                Vec::new()
            }
        };

        Ok(FleetStatusCountsReport {
            total: bucket_usize(counts.total.count),
            up: bucket_usize(counts.up.count),
            down: bucket_usize(counts.down.count),
            trouble: bucket_usize(counts.trouble.count),
            critical: bucket_usize(counts.critical.count),
            maintenance: bucket_usize(counts.maintenance.count),
            suspended: bucket_usize(counts.suspended.count),
            discovery: bucket_usize(counts.discovery.count),
            configuration_error: bucket_usize(counts.configuration_error.count),
            by_type,
            warnings,
        })
    }

    // -----------------------------------------------------------------------
    // 6. Org Context, IT Automation Execution Logs & Monitor Notes
    // -----------------------------------------------------------------------

    pub async fn get_tags(&self) -> Result<Vec<TagRecord>, AppError> {
        self.client().get("/tags").await
    }

    pub async fn get_rules(&self) -> Result<Vec<ConfigRuleRecord>, AppError> {
        self.client().get("/rules").await
    }

    pub async fn get_users(&self) -> Result<Vec<UserRecord>, AppError> {
        let mut users: Vec<UserRecord> = self.client().get("/users").await?;
        for u in &mut users {
            if u.zuid.trim().is_empty()
                && let Some(fallback) = ["user_id", "id"]
                    .iter()
                    .find_map(|k| extract_str_or_num_from_map(&u.extra, k))
            {
                u.zuid = fallback;
            }
            if u.display_name.trim().is_empty()
                && let Some(name) = extract_str_or_num_from_map(&u.extra, "name")
            {
                u.display_name = name;
            }
            if u.email_address.is_none() {
                u.email_address = extract_str_or_num_from_map(&u.extra, "email");
            }
        }
        Ok(users)
    }

    pub async fn get_status_dashboards(&self) -> Result<Vec<StatusDashboardRecord>, AppError> {
        self.client().get("/status_dashboards").await
    }

    pub async fn get_dashboard_views(&self) -> Result<Vec<DashboardViewRecord>, AppError> {
        self.client().get("/dashboard_views").await
    }

    pub async fn get_it_automation_logs(
        &self,
        date: Option<&str>,
        monitor_id: Option<&str>,
    ) -> Result<Vec<ItAutomationLogRecord>, AppError> {
        let resolved_date = match date.map(str::trim).filter(|s| !s.is_empty()) {
            Some(d) => d.to_string(),
            None => Local::now().format("%Y-%m-%d").to_string(),
        };
        let mut path = format!("/it_automation/log_report?date={resolved_date}");
        if let Some(mid) = monitor_id.map(str::trim).filter(|s| !s.is_empty()) {
            let encoded: String = url::form_urlencoded::byte_serialize(mid.as_bytes()).collect();
            path.push_str(&format!("&monitorId={encoded}"));
        }
        self.client().get(&path).await
    }

    /// Fetches monitor notes from `/monitors/notes/{id}`, gracefully treating
    /// HTTP `404` / Site24x7 `error_code: 1002` ("Data not found.") as an empty `Vec`.
    pub async fn get_monitor_notes_or_empty(&self, monitor_id: &str) -> Vec<MonitorNoteRecord> {
        let trimmed = monitor_id.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let path = format!("/monitors/notes/{trimmed}");
        match self.client().get::<Value>(&path).await {
            Ok(Value::Array(arr)) => arr
                .into_iter()
                .filter_map(|v| serde_json::from_value::<MonitorNoteRecord>(v).ok())
                .filter(|n| !n.note.trim().is_empty() || !n.note_id.trim().is_empty())
                .collect(),
            Ok(Value::Object(map)) => {
                if let Some(Value::Array(arr)) = map.get("notes") {
                    arr.iter()
                        .filter_map(|v| serde_json::from_value::<MonitorNoteRecord>(v.clone()).ok())
                        .collect()
                } else if let Ok(single) =
                    serde_json::from_value::<MonitorNoteRecord>(Value::Object(map))
                {
                    if single.note.trim().is_empty() && single.note_id.trim().is_empty() {
                        Vec::new()
                    } else {
                        vec![single]
                    }
                } else {
                    Vec::new()
                }
            }
            Ok(_) => Vec::new(),
            Err(err) if is_empty_notes_or_not_found(&err) => Vec::new(),
            Err(err) => {
                tracing::debug!(monitor_id = trimmed, error = %err, "Ignoring non-fatal monitor notes error");
                Vec::new()
            }
        }
    }

    /// Parallel fetch across `/tags`, `/rules`, `/users`, `/status_dashboards`, `/dashboard_views`,
    /// `/it_automation/log_report`, and optional `/monitors/notes/{id}` via `tokio::join!`.
    pub async fn get_org_context(
        &self,
        date: Option<&str>,
        monitor_id_or_name: Option<&str>,
    ) -> Result<OrgContextReport, AppError> {
        let mut warnings = Vec::new();
        let resolved_mon_id =
            if let Some(m) = monitor_id_or_name.map(str::trim).filter(|s| !s.is_empty()) {
                match self.resolve_monitor_identity(m).await {
                    Ok((id, _)) => Some(id),
                    Err(err) => {
                        warnings.push(format!("monitor resolution failed: {err}"));
                        None
                    }
                }
            } else {
                None
            };

        let (tags_res, rules_res, users_res, status_res, views_res, logs_res, monitor_notes) = tokio::join!(
            self.get_tags(),
            self.get_rules(),
            self.get_users(),
            self.get_status_dashboards(),
            self.get_dashboard_views(),
            self.get_it_automation_logs(date, resolved_mon_id.as_deref()),
            async {
                if let Some(ref mid) = resolved_mon_id {
                    self.get_monitor_notes_or_empty(mid).await
                } else {
                    Vec::new()
                }
            }
        );

        let tags = unwrap_or_warn(tags_res, "tags", &mut warnings);
        let rules = unwrap_or_warn(rules_res, "rules", &mut warnings);
        let users = unwrap_or_warn(users_res, "users", &mut warnings);
        let status_dashboards = unwrap_or_warn(status_res, "status_dashboards", &mut warnings);
        let dashboard_views = unwrap_or_warn(views_res, "dashboard_views", &mut warnings);
        let automation_logs = unwrap_or_warn(logs_res, "it_automation/log_report", &mut warnings);

        Ok(OrgContextReport {
            tags_count: tags.len(),
            rules_count: rules.len(),
            users_count: users.len(),
            status_dashboards_count: status_dashboards.len(),
            dashboard_views_count: dashboard_views.len(),
            automation_logs_count: automation_logs.len(),
            tags,
            rules,
            users,
            status_dashboards,
            dashboard_views,
            automation_logs,
            monitor_notes,
            warnings,
        })
    }

    // -----------------------------------------------------------------------
    // Internal helpers
    // -----------------------------------------------------------------------

    async fn resolve_monitor_identity(
        &self,
        id_or_name: &str,
    ) -> Result<(String, String), AppError> {
        let trimmed = id_or_name.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidArgument(
                "Monitor ID or name cannot be empty".to_string(),
            ));
        }
        if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
            return Ok((trimmed.to_string(), trimmed.to_string()));
        }
        let detail = self.get_monitor(trimmed).await?;
        Ok((detail.summary.monitor_id, detail.summary.name))
    }

    async fn resolve_group_id_only(&self, id_or_name: &str) -> Result<String, AppError> {
        let trimmed = id_or_name.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidArgument(
                "Group ID or name cannot be empty".to_string(),
            ));
        }
        if trimmed.chars().all(|c| c.is_ascii_digit()) {
            return Ok(trimmed.to_string());
        }
        let groups = self.list_monitor_groups(Some(false)).await?;
        let needle = trimmed.to_ascii_lowercase();
        groups
            .into_iter()
            .find(|g| {
                g.group_id.to_ascii_lowercase() == needle
                    || g.display_name.to_ascii_lowercase() == needle
            })
            .map(|g| g.group_id)
            .ok_or_else(|| {
                AppError::ResourceNotFound(format!("Monitor group '{id_or_name}' not found"))
            })
    }
}

pub(crate) fn parse_period_or_default(
    raw: Option<&str>,
    default: ReportPeriod,
) -> Result<ReportPeriod, AppError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => ReportPeriod::from_str(s),
        None => Ok(default),
    }
}

fn unwrap_or_warn<T: Default>(
    res: Result<T, AppError>,
    label: &str,
    warnings: &mut Vec<String>,
) -> T {
    match res {
        Ok(v) => v,
        Err(err) => {
            warnings.push(format!("{label} unavailable: {err}"));
            T::default()
        }
    }
}

fn is_empty_notes_or_not_found(err: &AppError) -> bool {
    match err {
        AppError::ResourceNotFound(_) => true,
        AppError::ApiError { code, .. } => *code == 1002,
        AppError::HttpStatus { status, body } => {
            *status == 404
                || body.contains("\"error_code\":1002")
                || body.contains("\"error_code\": 1002")
        }
        _ => false,
    }
}

fn parse_anomaly_item(v: &Value) -> Option<AnomalyItemRecord> {
    let obj = v.as_object()?;
    let monitor_id = obj
        .get("monitor_id")
        .or_else(|| obj.get("resource_id"))
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string();
    let monitor_name = obj
        .get("monitor_name")
        .or_else(|| obj.get("display_name"))
        .or_else(|| obj.get("resource_name"))
        .and_then(|x| x.as_str())
        .unwrap_or("-")
        .to_string();
    let attribute_name = obj
        .get("attribute_name")
        .or_else(|| obj.get("attribute"))
        .and_then(|x| x.as_str())
        .unwrap_or("-")
        .to_string();
    let severity = obj
        .get("severity")
        .or_else(|| obj.get("anomaly_level"))
        .and_then(|x| x.as_str())
        .unwrap_or("Likely")
        .to_string();
    let anomaly_score = obj.get("anomaly_score").and_then(value_to_f64);
    let occurred_time = obj
        .get("occurred_time")
        .or_else(|| obj.get("detected_time"))
        .and_then(|x| x.as_str())
        .map(ToOwned::to_owned);
    let detail = obj
        .get("reason")
        .or_else(|| obj.get("message"))
        .and_then(|x| x.as_str())
        .map(ToOwned::to_owned);
    Some(AnomalyItemRecord {
        monitor_id,
        monitor_name,
        attribute_name,
        severity,
        anomaly_score,
        occurred_time,
        detail,
    })
}

fn build_ranked_report(
    direction: &str,
    monitor_type: &str,
    period: ReportPeriod,
    limit: usize,
    raw: RawRankedReportData,
) -> RankedPerformanceReport {
    let items = raw
        .report
        .into_iter()
        .enumerate()
        .map(|(idx, item)| RankedPerformanceItem {
            rank: idx + 1,
            monitor_id: item.monitor_id,
            monitor_name: item.monitor_name,
            avg_response_time_ms: item.responsetime.average,
            min_response_time_ms: item.responsetime.min,
            max_response_time_ms: item.responsetime.max,
            avg_throughput_kbps: item.throughput.average,
            avg_firstbyte_ms: item.firstbyte_time.average,
        })
        .collect();
    RankedPerformanceReport {
        direction: direction.to_string(),
        monitor_type: monitor_type.to_string(),
        period: period.to_string(),
        limit,
        items,
    }
}

fn extract_str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(ToOwned::to_owned)
}

fn extract_str_or_num_from_map(map: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    match map.get(key)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn extract_i64_field(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(|x| match x {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    })
}

fn value_to_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn bucket_usize(v: Option<i64>) -> usize {
    v.and_then(|n| usize::try_from(n).ok()).unwrap_or(0)
}

fn is_weak_ssl_grade(grade: Option<&str>) -> bool {
    let Some(raw) = grade.map(str::trim).filter(|g| !g.is_empty() && *g != "-") else {
        return false;
    };
    let upper = raw.to_ascii_uppercase();
    !matches!(upper.as_str(), "A+" | "A" | "A-")
}
