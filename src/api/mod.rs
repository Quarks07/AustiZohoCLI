pub mod account_alerts;
pub mod automation_kb;
pub mod client;
pub mod endpoints;
pub mod mock_data;
pub mod models;
pub mod ops_runner;
pub mod phase1_endpoints;
pub mod phase1_models;
pub mod query;
pub mod rca;
pub mod rca_endpoints;
pub mod rca_models;

pub use account_alerts::AccountAlert;
pub use client::{BackendMode, Site24x7Client};
pub use endpoints::Site24x7Service;
pub use models::*;
pub use ops_runner::{CatalogRunResult, PlannedCatalogRequest};
pub use phase1_models::*;
pub use query::*;
pub use rca_models::*;

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::Router;
    use axum::extract::RawQuery;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use chrono::{Duration, Local, Utc};
    use tokio::net::TcpListener;

    use crate::api::ChangeAttribution;
    use crate::api::automation_kb;
    use crate::api::client::Site24x7Client;
    use crate::api::endpoints::Site24x7Service;
    use crate::api::models::{MonitorRecord, MonitorStatus, ReportPeriod};
    use crate::api::query::{
        AvailabilitySortField, DashboardSortField, EventFilter, EventSortField, MonitorFilter,
        MonitorSortField, SortOrder,
    };
    use crate::auth::AuthManager;
    use crate::auth::store::{TokenBundle, TokenStore};
    use crate::config::{AppConfig, DataCenter};
    use crate::error::AppError;

    struct StaticTokenStore {
        bundle: TokenBundle,
    }

    impl TokenStore for StaticTokenStore {
        fn load(&self) -> Result<Option<TokenBundle>, AppError> {
            Ok(Some(self.bundle.clone()))
        }

        fn save(&self, _bundle: &TokenBundle) -> Result<(), AppError> {
            Ok(())
        }

        fn delete(&self) -> Result<(), AppError> {
            Ok(())
        }

        fn backend_description(&self) -> String {
            "static-test".to_string()
        }
    }

    fn mock_service() -> Site24x7Service {
        Site24x7Service::new(Site24x7Client::mock())
    }

    #[tokio::test]
    async fn mock_list_monitors_filter_and_sort() {
        let svc = mock_service();

        // Filter by statuses: down, trouble
        let res = svc
            .list_monitors(
                &MonitorFilter {
                    statuses: vec![MonitorStatus::Down, MonitorStatus::Trouble],
                    ..Default::default()
                },
                MonitorSortField::Status,
                SortOrder::Asc,
                1,
                50,
                None,
            )
            .await
            .expect("list_monitors down,trouble");
        assert_eq!(res.total_items, 3);
        assert_eq!(res.items[0].status, MonitorStatus::Down);
        assert_eq!(res.items[1].status, MonitorStatus::Down);
        assert_eq!(res.items[2].status, MonitorStatus::Trouble);

        // Filter by type RESTAPI and sort by response_time desc
        let api_res = svc
            .list_monitors(
                &MonitorFilter {
                    monitor_type: Some("RESTAPI".to_string()),
                    ..Default::default()
                },
                MonitorSortField::ResponseTime,
                SortOrder::Desc,
                1,
                50,
                None,
            )
            .await
            .expect("list_monitors RESTAPI");
        assert_eq!(api_res.total_items, 4);
        assert_eq!(api_res.items[0].monitor_id, "mon-103");
        assert_eq!(api_res.items[0].response_time_ms, Some(2450.0));
        assert_eq!(api_res.items[1].monitor_id, "mon-104");

        // Filter by group name and search substring
        let search_res = svc
            .list_monitors(
                &MonitorFilter {
                    group: Some("Core APIs".to_string()),
                    search: Some("graphql".to_string()),
                    ..Default::default()
                },
                MonitorSortField::Name,
                SortOrder::Asc,
                1,
                50,
                None,
            )
            .await
            .expect("list_monitors group + search");
        assert_eq!(search_res.total_items, 1);
        assert_eq!(search_res.items[0].monitor_id, "mon-105");
        assert_eq!(
            search_res.items[0].target.as_deref(),
            Some("https://api.acme.io/graphql")
        );
    }

    #[tokio::test]
    async fn mock_get_monitor_by_id_name_and_not_found() {
        let svc = mock_service();

        let by_id = svc.get_monitor("mon-103").await.expect("by id");
        assert_eq!(by_id.summary.name, "Payments Gateway API");
        assert_eq!(by_id.poll_frequency_mins, Some(1));
        assert_eq!(by_id.timeout_secs, Some(10));
        assert_eq!(by_id.locations, vec!["US-East", "EU-Central"]);

        let by_name = svc
            .get_monitor("payments gateway api")
            .await
            .expect("by case-insensitive name");
        assert_eq!(by_name.summary.monitor_id, "mon-103");

        let err = svc
            .get_monitor("does-not-exist")
            .await
            .expect_err("unknown monitor should error");
        assert!(matches!(err, AppError::ResourceNotFound(_)));
    }

    #[tokio::test]
    async fn mock_dashboard_overview_group_and_type_math() {
        let svc = mock_service();

        let overview = svc
            .get_dashboard_overview(false, None, None)
            .await
            .expect("dashboard overview");
        assert!(overview.p50_response_time_ms.is_some());
        assert!(overview.p95_response_time_ms.is_some());
        assert!(overview.p99_response_time_ms.is_some());
        assert!(!overview.outliers.is_empty());
        assert_eq!(overview.outliers[0].monitor_id, "mon-103");
        assert_eq!(overview.total_monitors, 12);
        assert_eq!(overview.up, 7);
        assert_eq!(overview.down, 2);
        assert_eq!(overview.trouble, 1);
        assert_eq!(overview.critical, 1);
        assert_eq!(overview.maintenance, 1);
        assert_eq!(overview.suspended, 0);
        assert_eq!(
            overview.up
                + overview.down
                + overview.trouble
                + overview.critical
                + overview.maintenance
                + overview.suspended,
            overview.total_monitors
        );
        let expected_pct = (7.0 / 12.0) * 100.0;
        assert!((overview.health_pct - expected_pct).abs() < 1e-6);
        assert_eq!(overview.failing_monitors.len(), 4);
        assert_eq!(overview.slowest_monitors.len(), 5);
        assert_eq!(overview.slowest_monitors[0].monitor_id, "mon-103");

        let by_group = svc
            .get_dashboard_by_group(DashboardSortField::Name, SortOrder::Asc)
            .await
            .expect("dashboard by group");
        assert_eq!(by_group.len(), 4);
        let group_total: usize = by_group.iter().map(|g| g.total).sum();
        assert_eq!(group_total, 12);
        for g in &by_group {
            assert_eq!(
                g.up + g.down + g.trouble + g.critical + g.maintenance,
                g.total
            );
        }

        let by_type = svc
            .get_dashboard_by_type(DashboardSortField::Total, SortOrder::Desc)
            .await
            .expect("dashboard by type");
        assert_eq!(by_type.len(), 6);
        let type_total: usize = by_type.iter().map(|t| t.total).sum();
        assert_eq!(type_total, 12);
        assert_eq!(by_type[0].bucket_id, "RESTAPI");
        assert_eq!(by_type[0].total, 4);
    }

    #[tokio::test]
    async fn mock_events_pagination_filtering_and_sorting() {
        let svc = mock_service();

        let p1 = svc
            .list_events(
                &EventFilter::default(),
                EventSortField::Time,
                SortOrder::Desc,
                1,
                25,
                None,
            )
            .await
            .expect("events page 1");
        assert_eq!(p1.items.len(), 25);
        assert!(p1.total_items >= 30);
        assert_eq!(p1.total_pages, 2);
        assert!(p1.items[0].timestamp >= p1.items[1].timestamp);

        let p2 = svc
            .list_events(
                &EventFilter::default(),
                EventSortField::Time,
                SortOrder::Desc,
                2,
                25,
                None,
            )
            .await
            .expect("events page 2");
        assert_eq!(p2.items.len(), p1.total_items - 25);

        let sev_filtered = svc
            .list_events(
                &EventFilter {
                    severities: vec!["down".to_string(), "critical".to_string()],
                    period: Some(ReportPeriod::Last24Hours),
                    ..Default::default()
                },
                EventSortField::Severity,
                SortOrder::Asc,
                1,
                50,
                None,
            )
            .await
            .expect("filtered events");
        assert!(!sev_filtered.items.is_empty());
        assert!(sev_filtered.items.iter().all(|e| {
            e.severity.eq_ignore_ascii_case("down") || e.severity.eq_ignore_ascii_case("critical")
        }));

        let alarms = svc.list_alarms().await.expect("list alarms");
        assert_eq!(alarms.len(), 4);
    }

    #[tokio::test]
    async fn mock_reports_outages_and_poll_logs() {
        let svc = mock_service();

        // Single monitor availability
        let avail_single = svc
            .get_availability_report(
                "mon-103",
                ReportPeriod::Last7Days,
                AvailabilitySortField::Availability,
                SortOrder::Asc,
                None,
            )
            .await
            .expect("single monitor availability");
        assert_eq!(avail_single.len(), 1);
        assert_eq!(avail_single[0].monitor_id, "mon-103");
        assert_eq!(avail_single[0].period, "7d");
        assert!(avail_single[0].sla_breached);

        // Group availability
        let avail_group = svc
            .get_availability_report(
                "Core APIs",
                ReportPeriod::Last24Hours,
                AvailabilitySortField::Availability,
                SortOrder::Asc,
                None,
            )
            .await
            .expect("group availability");
        assert_eq!(avail_group.len(), 4);
        assert!(avail_group[0].availability_pct <= avail_group[1].availability_pct);

        // Single monitor & group performance
        let perf_single = svc
            .get_performance_report("mon-103", Some("response_time"), ReportPeriod::Last24Hours)
            .await
            .expect("single monitor performance");
        assert_eq!(perf_single.len(), 1);
        assert_eq!(perf_single[0].max_value, Some(2450.0));

        let perf_group = svc
            .get_performance_report(
                "grp_core_api",
                Some("response_time"),
                ReportPeriod::Last24Hours,
            )
            .await
            .expect("group performance");
        assert_eq!(perf_group.len(), 4);

        // Summary report
        let summary = svc
            .get_summary_report("Payments Gateway API", ReportPeriod::Last7Days)
            .await
            .expect("summary report");
        assert_eq!(summary.monitor_id, "mon-103");
        assert_eq!(summary.outage_count, 2);

        // Outages
        let outages = svc
            .list_outages(Some("mon-103"), Some(ReportPeriod::Last7Days), true, 1, 25)
            .await
            .expect("outages");
        assert_eq!(outages.total_items, 2);
        assert_eq!(outages.items[0].status, "Ongoing");

        // Poll logs
        let logs = svc
            .get_poll_logs("mon-103", None, 2)
            .await
            .expect("poll logs");
        assert_eq!(logs.len(), 2);
        assert_eq!(logs[0].status, MonitorStatus::Down);

        // Monitor groups
        let groups = svc.list_monitor_groups(None).await.expect("monitor groups");
        assert_eq!(groups.len(), 4);
    }

    #[tokio::test]
    async fn live_http_client_sends_headers_and_maps_api_errors_and_429() {
        let monitors_hits = Arc::new(AtomicUsize::new(0));
        let monitors_hits_clone = Arc::clone(&monitors_hits);

        let app = Router::new()
            .route(
                "/api/current_status",
                get(|headers: HeaderMap| async move {
                    let accept = headers
                        .get("accept")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    assert_eq!(accept, "application/json; version=2.0");
                    assert_eq!(auth, "Zoho-oauthtoken test-live-access-token");

                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitors":[{"monitor_id":"m1","name":"Live Mon","monitor_type":"URL","status":1,"attribute_value":42.0}]}}"#,
                    )
                }),
            )
            .route(
                "/api/monitors",
                get(move |headers: HeaderMap| {
                    let hits = Arc::clone(&monitors_hits_clone);
                    async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        assert_eq!(auth, "Zoho-oauthtoken test-live-access-token");
                        hits.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":[{"monitor_id":"m1","display_name":"Live Mon","type":"URL","website":"https://live.example.com"}]}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/api_error",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":2501,"message":"Invalid monitor_id provided"}"#,
                    )
                }),
            )
            .route(
                "/api/rate_limited",
                get(|| async {
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        r#"{"code":429,"message":"Daily API limit exceeded"}"#,
                    )
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve test api");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-live-access-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::Com,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth = Arc::new(
            AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth manager"),
        );

        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("live client");
        let svc = Site24x7Service::new(client);

        // First call populates /monitors cache; second call reuses cache
        let first = svc
            .list_monitors(
                &MonitorFilter::default(),
                MonitorSortField::Name,
                SortOrder::Asc,
                1,
                25,
                None,
            )
            .await
            .expect("first live call");
        assert_eq!(first.total_items, 1);
        assert_eq!(first.cache_hit, Some(false));
        assert_eq!(
            first.items[0].target.as_deref(),
            Some("https://live.example.com")
        );

        let _second = svc
            .list_monitors(
                &MonitorFilter::default(),
                MonitorSortField::Name,
                SortOrder::Asc,
                1,
                25,
                None,
            )
            .await
            .expect("second live call");
        assert_eq!(monitors_hits.load(Ordering::SeqCst), 1);

        // Non-zero Site24x7 JSON code maps to AppError::ApiError
        let api_err = svc
            .client()
            .get::<serde_json::Value>("/api_error")
            .await
            .expect_err("non-zero code should fail");
        assert!(matches!(api_err, AppError::ApiError { code: 2501, .. }));

        // HTTP 429 maps to AppError::RateLimited
        let rate_err = svc
            .client()
            .get::<serde_json::Value>("/rate_limited")
            .await
            .expect_err("429 should map to RateLimited");
        assert!(matches!(rate_err, AppError::RateLimited(_)));

        server_handle.abort();
    }

    #[tokio::test]
    async fn live_nested_monitor_groups_flatten_and_events_fallback() {
        let app = Router::new()
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{
                          "code": 0,
                          "message": "success",
                          "data": {
                            "monitors": [
                              {"monitor_id": "m-top", "name": "Top Web", "type": "URL", "status": "1", "response_time": "55.5"},
                              {"monitor_id": "m-dup", "name": "Shared DB", "type": "SERVER", "status": 0, "attribute_value": null, "outage_reason": "Connection lost"}
                            ],
                            "monitor_groups": [
                              {
                                "group_id": "g-100",
                                "group_name": "Backend Group",
                                "monitors": [
                                  {"monitor_id": "m-dup", "name": "Shared DB", "type": "SERVER", "status": "0", "response_time": "910.0"},
                                  {"monitor_id": "m-nested", "name": "Nested Worker", "type": "RESTAPI", "status": "2", "attribute_value": "420.2"}
                                ]
                              }
                            ]
                          }
                        }"#,
                    )
                }),
            )
            .route(
                "/api/monitors",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/monitor_groups",
                get(|| async { (StatusCode::NOT_FOUND, r#"{"code":404,"message":"not found"}"#) }),
            )
            .route(
                "/api/reports/outage/{id}",
                get(|| async { (StatusCode::NOT_FOUND, r#"{"code":404,"message":"no outage endpoint"}"#) }),
            );

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve test api");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::Com,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth = Arc::new(
            AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth manager"),
        );
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("live client");
        let svc = Site24x7Service::new(client);

        let listed = svc
            .list_monitors(
                &MonitorFilter::default(),
                MonitorSortField::Name,
                SortOrder::Asc,
                1,
                25,
                None,
            )
            .await
            .expect("list_monitors with nested groups");
        assert_eq!(listed.total_items, 3);

        let dup = listed
            .items
            .iter()
            .find(|m| m.monitor_id == "m-dup")
            .expect("m-dup");
        assert_eq!(dup.status, MonitorStatus::Down);
        assert_eq!(dup.response_time_ms, Some(910.0));
        assert_eq!(dup.outage_reason.as_deref(), Some("Connection lost"));
        assert_eq!(dup.group_ids, vec!["g-100"]);
        assert_eq!(dup.group_names, vec!["Backend Group"]);

        let nested = listed
            .items
            .iter()
            .find(|m| m.monitor_id == "m-nested")
            .expect("m-nested");
        assert_eq!(nested.status, MonitorStatus::Trouble);
        assert_eq!(nested.response_time_ms, Some(420.2));
        assert_eq!(nested.group_names, vec!["Backend Group"]);

        // list_events gracefully falls back to active issues when /reports/outage returns 404
        let events = svc
            .list_events(
                &EventFilter::default(),
                EventSortField::Time,
                SortOrder::Desc,
                1,
                25,
                None,
            )
            .await
            .expect("list_events fallback succeeds");
        assert_eq!(events.total_items, 2);

        let verified = svc.verify_connection().await.expect("verify connection");
        assert_eq!(verified.total_monitors, 3);
        assert_eq!(verified.up, 1);
        assert_eq!(verified.down, 1);
        assert_eq!(verified.trouble, 1);

        server_handle.abort();
    }

    #[tokio::test]
    async fn live_reports_queries_and_field_fallbacks() {
        let today = Local::now().format("%Y-%m-%d").to_string();
        let expected_today = today.clone();

        let app = Router::new()
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{
                          "code": 0,
                          "message": "success",
                          "data": {
                            "monitors": [
                              {"monitor_id": "77012000000009001", "name": "Checkout Live", "type": "URL", "status": 1, "response_time": 120}
                            ],
                            "monitor_groups": [
                              {
                                "group_id": "77012000000004538",
                                "group_name": "Production IN Web",
                                "monitors": [
                                  {"monitor_id": "77012000000009002", "name": "Search API", "type": "RESTAPI", "status": 1, "response_time": 85}
                                ]
                              }
                            ]
                          }
                        }"#,
                    )
                }),
            )
            .route(
                "/api/monitors",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/monitor_groups",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{
                          "code": 0,
                          "message": "success",
                          "data": [
                            {"group_id": "77012000000004538", "display_name": "Production IN Web", "monitors": ["77012000000009002"]}
                          ]
                        }"#,
                    )
                }),
            )
            .route(
                "/api/reports/performance/{id}",
                get(|RawQuery(query): RawQuery| async move {
                    let q = query.unwrap_or_default();
                    if q.contains("attribute=") && !q.contains("report_attribute=") {
                        return (
                            StatusCode::BAD_REQUEST,
                            r#"{"error_code":1107,"message":"An extra parameter attribute found in your request."}"#
                                .to_string(),
                        );
                    }
                    if q.contains("report_attribute=cpu") {
                        return (
                            StatusCode::OK,
                            r#"{
                              "code": 0,
                              "message": "success",
                              "data": {
                                "info": {"resource_name": "Checkout Live", "unit": "%"},
                                "summary_details": {"min": "12.5", "average": "34.2", "max": "81.0", "latest": "29.0", "count": 4}
                              }
                            }"#
                            .to_string(),
                        );
                    }
                    assert_eq!(q, "period=1");
                    (
                        StatusCode::OK,
                        r#"{
                          "code": 0,
                          "message": "success",
                          "data": {
                            "info": {"resource_name": "Checkout Live", "unit": "ms"},
                            "summary_details": {"min": 40, "avg": 115.5, "max": 310},
                            "chart_data": [["2026-12-10T10:00:00Z", 110], ["2026-12-10T10:05:00Z", 132]]
                          }
                        }"#
                        .to_string(),
                    )
                }),
            )
            .route(
                "/api/reports/log_reports/{id}",
                get(move |RawQuery(query): RawQuery| {
                    let expected_today = expected_today.clone();
                    async move {
                        let q = query.unwrap_or_default();
                        if !q.contains("date=") {
                            return (
                                StatusCode::BAD_REQUEST,
                                r#"{"error_code":1005,"message":" date : null"}"#.to_string(),
                            );
                        }
                        if q != format!("date={expected_today}") && q != "date=2026-12-09" {
                            return (
                                StatusCode::BAD_REQUEST,
                                format!(r#"{{"error_code":1005,"message":"unexpected query {q}"}}"#),
                            );
                        }
                        (
                            StatusCode::OK,
                            r#"{
                              "code": 0,
                              "message": "success",
                              "data": {
                                "resource_name": "Checkout Live",
                                "report": [
                                  {
                                    "checked_time": "2026-12-10T09:59:00+05:30",
                                    "location_name": "Mumbai",
                                    "status": "Down",
                                    "response_time": "1540",
                                    "reason": "HTTP 502"
                                  },
                                  {
                                    "checked_time": "2026-12-10T09:58:00+05:30",
                                    "location_name": "Chennai",
                                    "status": 1,
                                    "response_time": 98,
                                    "detail": "OK"
                                  }
                                ]
                              }
                            }"#
                            .to_string(),
                        )
                    }
                }),
            )
            .route(
                "/api/reports/availability_summary/group/{id}",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{
                          "code": 0,
                          "message": "success",
                          "data": {
                            "info": {"group_name": "Production IN Web"},
                            "availability_percentage": "99.92",
                            "downtime": "4m 12s",
                            "downtime_secs": 252,
                            "outages": 1
                          }
                        }"#,
                    )
                }),
            )
            .route(
                "/api/reports/availability_summary/{id}",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{
                          "code": 0,
                          "message": "success",
                          "data": {
                            "info": {"resource_type": "URL"},
                            "availability_percentage": 100.0,
                            "downtime_duration": "0s",
                            "outage_count": 0
                          }
                        }"#,
                    )
                }),
            )
            .route(
                "/api/reports/summary/{id}",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{
                          "code": 0,
                          "message": "success",
                          "data": {
                            "info": {"resource_type": "URL"},
                            "summary_details": {"availability_percentage": "99.95", "downtime_duration": "2m", "outage_count": 1},
                            "performance_details": {"average_response_time": "142.8", "min_response_time": "65", "max_response_time": "410"}
                          }
                        }"#,
                    )
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve test api");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::In,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth = Arc::new(
            AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth manager"),
        );
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("live client");
        let svc = Site24x7Service::new(client);

        // 1. Performance omits attribute/report_attribute when default ("response_time" or None)
        let perf_default = svc
            .get_performance_report(
                "77012000000009001",
                Some("response_time"),
                ReportPeriod::Last24Hours,
            )
            .await
            .expect("default performance report omits attribute");
        assert_eq!(perf_default.len(), 1);
        assert_eq!(perf_default[0].monitor_name, "Checkout Live");
        assert_eq!(perf_default[0].avg_value, Some(115.5));
        assert_eq!(perf_default[0].latest_value, Some(132.0));
        assert_eq!(perf_default[0].sample_count, 2);

        // 1b. Explicit non-default attribute sends report_attribute=cpu
        let perf_cpu = svc
            .get_performance_report("77012000000009001", Some("cpu"), ReportPeriod::Last24Hours)
            .await
            .expect("cpu performance report");
        assert_eq!(perf_cpu[0].attribute, "cpu");
        assert_eq!(perf_cpu[0].unit, "%");
        assert_eq!(perf_cpu[0].avg_value, Some(34.2));

        // 2. Poll logs defaults date to today and parses string status/checked_time/report
        let logs_default = svc
            .get_poll_logs("77012000000009001", None, 10)
            .await
            .expect("poll logs default today");
        assert_eq!(logs_default.len(), 2);
        assert_eq!(logs_default[0].status, MonitorStatus::Down);
        assert_eq!(logs_default[0].location, "Mumbai");
        assert_eq!(logs_default[0].response_time_ms, Some(1540.0));
        assert_eq!(logs_default[1].status, MonitorStatus::Up);

        let logs_dated = svc
            .get_poll_logs("77012000000009001", Some("2026-12-09"), 1)
            .await
            .expect("poll logs explicit date");
        assert_eq!(logs_dated.len(), 1);

        // 3. Availability monitor fallback name + group name/type
        let avail_mon = svc
            .get_availability_report(
                "77012000000009001",
                ReportPeriod::Last7Days,
                AvailabilitySortField::Availability,
                SortOrder::Asc,
                None,
            )
            .await
            .expect("monitor availability");
        assert_eq!(avail_mon[0].monitor_name, "Checkout Live");
        assert_eq!(avail_mon[0].monitor_type, "URL");
        assert!(!avail_mon[0].sla_breached);

        let avail_grp = svc
            .get_availability_report(
                "77012000000004538",
                ReportPeriod::Last7Days,
                AvailabilitySortField::Availability,
                SortOrder::Asc,
                Some(99.95),
            )
            .await
            .expect("group availability");
        assert_eq!(avail_grp[0].monitor_name, "Production IN Web");
        assert_eq!(avail_grp[0].monitor_type, "GROUP");
        assert!((avail_grp[0].availability_pct - 99.92).abs() < 0.001);
        assert!(avail_grp[0].sla_breached);
        assert!((avail_grp[0].sla_margin_pct - (-0.03)).abs() < 0.001);

        // 4. Summary extracts performance_details + monitor fallback name
        let summary = svc
            .get_summary_report("77012000000009001", ReportPeriod::Last24Hours)
            .await
            .expect("summary report");
        assert_eq!(summary.monitor_name, "Checkout Live");
        assert_eq!(summary.avg_response_time_ms, Some(142.8));
        assert_eq!(summary.min_response_time_ms, Some(65.0));
        assert_eq!(summary.max_response_time_ms, Some(410.0));
        assert!((summary.availability_pct - 99.95).abs() < 0.001);

        server_handle.abort();
    }

    #[tokio::test]
    async fn ttl_cache_reuses_current_status_and_bypasses_on_refresh() {
        let status_hits = Arc::new(AtomicUsize::new(0));
        let groups_hits = Arc::new(AtomicUsize::new(0));
        let status_hits_c = Arc::clone(&status_hits);
        let groups_hits_c = Arc::clone(&groups_hits);

        let app = Router::new()
            .route(
                "/api/current_status",
                get(move || {
                    let status_hits_c = Arc::clone(&status_hits_c);
                    async move {
                        status_hits_c.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{
                              "code": 0,
                              "message": "success",
                              "data": {
                                "monitors": [
                                  {"monitor_id": "m-1", "name": "Fast API", "type": "RESTAPI", "status": 1, "response_time": 120},
                                  {"monitor_id": "m-2", "name": "Slow DB", "type": "SERVER", "status": 0, "response_time": 2100, "outage_reason": "Timeout"}
                                ]
                              }
                            }"#,
                        )
                    }
                }),
            )
            .route(
                "/api/monitor_groups",
                get(move || {
                    let groups_hits_c = Arc::clone(&groups_hits_c);
                    async move {
                        groups_hits_c.fetch_add(1, Ordering::SeqCst);
                        (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#)
                    }
                }),
            )
            .route(
                "/api/monitors",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/reports/outage/{id}",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"outages":[]}}"#,
                    )
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::Com,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        // First call populates TTL cache (1 HTTP hit)
        let first = svc
            .list_monitors(
                &MonitorFilter::default(),
                MonitorSortField::Name,
                SortOrder::Asc,
                1,
                25,
                None,
            )
            .await
            .expect("first");
        assert_eq!(first.cache_hit, Some(false));
        assert!(first.fetched_at.is_some());
        assert_eq!(status_hits.load(Ordering::SeqCst), 1);
        assert_eq!(groups_hits.load(Ordering::SeqCst), 0);

        // First explicit monitor_groups call populates TTL cache (1 HTTP hit); second reuses it
        let _ = svc.list_monitor_groups(None).await.expect("groups first");
        let _ = svc.list_monitor_groups(None).await.expect("groups cached");
        assert_eq!(groups_hits.load(Ordering::SeqCst), 1);

        // Second & third calls hit TTL cache with 0 additional HTTP round-trips
        let dash = svc
            .get_dashboard_overview(false, None, None)
            .await
            .expect("cached dashboard");
        assert!(dash.cache_hit);
        assert_eq!(status_hits.load(Ordering::SeqCst), 1);

        let ev = svc
            .list_events(
                &EventFilter::default(),
                EventSortField::Time,
                SortOrder::Desc,
                1,
                10,
                None,
            )
            .await
            .expect("cached events");
        assert_eq!(ev.cache_hit, Some(true));
        assert_eq!(status_hits.load(Ordering::SeqCst), 1);

        // refresh=true bypasses cache and hits live HTTP again
        let refreshed = svc
            .list_monitors(
                &MonitorFilter::default(),
                MonitorSortField::Name,
                SortOrder::Asc,
                1,
                25,
                Some(true),
            )
            .await
            .expect("refreshed");
        assert_eq!(refreshed.cache_hit, Some(false));
        assert_eq!(status_hits.load(Ordering::SeqCst), 2);
        let _ = svc
            .list_monitor_groups(Some(true))
            .await
            .expect("groups refreshed");
        assert_eq!(groups_hits.load(Ordering::SeqCst), 2);

        server_handle.abort();
    }

    #[tokio::test]
    async fn parallel_triage_and_monitor_timeline_with_partial_failures() {
        let status_hits = Arc::new(AtomicUsize::new(0));
        let status_hits_c = Arc::clone(&status_hits);

        let app = Router::new()
            .route(
                "/api/current_status",
                get(move || {
                    let status_hits_c = Arc::clone(&status_hits_c);
                    async move {
                        status_hits_c.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{
                              "code": 0,
                              "message": "success",
                              "data": {
                                "monitors": [
                                  {"monitor_id": "m-1", "name": "Web 1", "type": "URL", "status": 1, "response_time": 100},
                                  {"monitor_id": "m-2", "name": "Web 2", "type": "URL", "status": 1, "response_time": 200},
                                  {"monitor_id": "m-3", "name": "API Slow", "type": "RESTAPI", "status": 2, "response_time": 400, "outage_reason": "Elevated latency"},
                                  {"monitor_id": "m-4", "name": "Gateway Down", "type": "RESTAPI", "status": 0, "response_time": 2500, "outage_reason": "HTTP 502"}
                                ]
                              }
                            }"#,
                        )
                    }
                }),
            )
            .route(
                "/api/monitor_groups",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/monitors",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/monitors/{id}",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitor_id":"m-4","display_name":"Gateway Down","type":"RESTAPI","check_frequency":"1","timeout":10,"locations":["Mumbai"],"website":"https://api.example.in/pay"}}"#,
                    )
                }),
            )
            .route(
                "/api/reports/outage/{id}",
                get(|| async {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        r#"{"code":500,"message":"outage backend unavailable"}"#,
                    )
                }),
            )
            .route(
                "/api/reports/log_reports/{id}",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{
                          "code": 0,
                          "message": "success",
                          "data": {
                            "logs": [
                              {"checked_time": "2026-12-10T10:15:00+05:30", "location": "Mumbai", "status": 0, "response_time": 2500, "detail": "HTTP 502"}
                            ]
                          }
                        }"#,
                    )
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::In,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        // Cold triage snapshot hits /current_status ONLY ONCE despite 4 parallel sub-tasks
        let triage1 = svc
            .get_triage_snapshot(Some(5), Some(5), None)
            .await
            .expect("triage snapshot");
        assert_eq!(status_hits.load(Ordering::SeqCst), 1);
        assert!(!triage1.cache_hit);
        assert_eq!(triage1.failing_monitors.len(), 2);
        assert_eq!(triage1.failing_monitors[0].monitor_id, "m-4");
        assert_eq!(triage1.overview.outliers.len(), 1);
        assert_eq!(triage1.overview.outliers[0].monitor_id, "m-4");

        // Second triage hits cache (still 1 HTTP call)
        let triage2 = svc
            .get_triage_snapshot(Some(5), Some(5), None)
            .await
            .expect("cached triage snapshot");
        assert!(triage2.cache_hit);
        assert_eq!(status_hits.load(Ordering::SeqCst), 1);

        // Timeline succeeds even when /reports/outage fails, capturing partial warning
        let timeline = svc
            .get_monitor_timeline("m-4", ReportPeriod::Last24Hours, 10, None, None)
            .await
            .expect("timeline succeeds despite partial error");
        assert_eq!(timeline.monitor_id, "m-4");
        assert!(timeline.detail.is_some());
        assert_eq!(timeline.poll_logs.len(), 1);
        assert_eq!(timeline.outages.len(), 0);
        assert!(
            timeline.warnings.iter().any(|w| w.starts_with("outages:")),
            "expected outages warning, got: {:?}",
            timeline.warnings
        );

        server_handle.abort();
    }

    #[tokio::test]
    async fn latency_percentiles_outliers_and_sla_math() {
        let svc = mock_service();
        let overview = svc
            .get_dashboard_overview(false, None, None)
            .await
            .expect("overview");

        let p50 = overview.p50_response_time_ms.expect("p50");
        let p95 = overview.p95_response_time_ms.expect("p95");
        let p99 = overview.p99_response_time_ms.expect("p99");
        assert!(p50 <= p95 && p95 <= p99, "p50={p50} p95={p95} p99={p99}");

        let threshold = 1500.0_f64.max(2.5 * p50);
        assert!(
            overview
                .outliers
                .iter()
                .all(|m| m.response_time_ms.is_some_and(|rt| rt > threshold)),
            "all outliers must exceed threshold {threshold}"
        );

        // SLA math with custom target 99.5 vs default 99.9
        let avail_default = svc
            .get_availability_report(
                "grp_core_api",
                ReportPeriod::Last7Days,
                AvailabilitySortField::Availability,
                SortOrder::Asc,
                None,
            )
            .await
            .expect("default sla");
        assert!((avail_default[0].sla_target_pct - 99.9).abs() < 1e-4);
        assert!(avail_default[0].sla_breached);
        assert!(avail_default[0].sla_margin_pct < 0.0);

        let avail_relaxed = svc
            .get_availability_report(
                "mon-103",
                ReportPeriod::Last7Days,
                AvailabilitySortField::Availability,
                SortOrder::Asc,
                Some(95.0),
            )
            .await
            .expect("relaxed sla");
        assert!(!avail_relaxed[0].sla_breached);
        assert!(avail_relaxed[0].sla_margin_pct > 0.0);
    }

    #[tokio::test]
    async fn rca_outage_patterns_detects_clusters_flapping_and_cascading() {
        let svc = mock_service();

        // Days clamp: 7 -> 30, 120 -> 90
        let analysis = svc
            .analyze_outage_patterns("mon-103", &["mon-104".to_string()], Some(7), None, None)
            .await
            .expect("outage pattern analysis");
        assert_eq!(analysis.days, 30);
        assert_eq!(analysis.monitor_id, "mon-103");
        assert_eq!(analysis.total_outages, 5);
        assert!(analysis.mttr_secs.is_some());
        assert!(analysis.mtbf_secs.is_some());
        assert!(
            analysis
                .recurring_hour_clusters
                .iter()
                .any(|c| c.label == "16:00 UTC" && c.count >= 4),
            "expected 16:00 UTC cluster, got: {:?}",
            analysis.recurring_hour_clusters
        );
        assert!(
            !analysis.flapping_episodes.is_empty(),
            "expected flapping episode on Nov 24"
        );
        assert!(
            analysis
                .cascading_correlations
                .iter()
                .any(|c| c.dependent_monitor_id == "mon-104" && c.delta_secs.abs() <= 300),
            "expected mon-104 cascading correlation within ±5m, got: {:?}",
            analysis.cascading_correlations
        );
        assert!(!analysis.probable_root_cause.is_empty());

        let clamped_90 = svc
            .analyze_outage_patterns("mon-103", &[], Some(180), Some(false), None)
            .await
            .expect("clamped 90d");
        assert_eq!(clamped_90.days, 90);
    }

    #[tokio::test]
    async fn rca_alerting_audit_catches_bad_thresholds_gaps_and_missed_alerts() {
        let svc = mock_service();
        let report = svc
            .audit_alerting_config(None, Some(30), None)
            .await
            .expect("account-wide alerting audit");

        assert_eq!(report.scope, "account");
        assert_eq!(report.monitors_audited, 12);

        // Threshold misconfig: cpu_util_trouble=5% (<20%), inverted mem_util, tight 30ms API threshold
        assert!(
            report
                .misconfigurations
                .iter()
                .any(|m| m.field == "cpu_util_trouble" && m.value == "5%"),
            "expected cpu > 5% misconfig, got: {:?}",
            report.misconfigurations
        );
        assert!(
            report
                .misconfigurations
                .iter()
                .any(|m| m.field.contains("mem_util")),
            "expected inverted mem_util misconfig, got: {:?}",
            report.misconfigurations
        );
        assert!(
            report
                .misconfigurations
                .iter()
                .any(|m| m.profile_id == "tp-api-tight"),
            "expected tight API response-time misconfig"
        );

        // Gaps: missing notification/user_groups on mon-111, empty ug-empty on mon-106, disabled np-silent on mon-104
        assert!(
            report
                .gaps
                .iter()
                .any(|g| g.monitor_id == "mon-111" && g.category == "missing_notification_profile"),
            "expected missing notification profile on mon-111"
        );
        assert!(
            report
                .gaps
                .iter()
                .any(|g| g.monitor_id == "mon-106" && g.category == "empty_alert_contacts"),
            "expected empty contacts on mon-106"
        );
        assert!(
            report
                .gaps
                .iter()
                .any(|g| g.monitor_id == "mon-104" && g.category == "disabled_alert_channels"),
            "expected disabled alert channels on mon-104"
        );

        // Third-party integration gaps: unmapped pagerduty + inactive opsgenie
        assert!(
            report
                .third_party_findings
                .iter()
                .any(|f| f.integration_id == "tp-pagerduty-unmapped"),
            "expected unmapped PagerDuty finding"
        );
        assert!(
            report
                .third_party_findings
                .iter()
                .any(|f| f.integration_id == "tp-opsgenie-broken"),
            "expected inactive Opsgenie finding"
        );

        // Missed alert: out-103-1 / out-111-1 lack alert logs
        assert!(
            report
                .missed_alerts
                .iter()
                .any(|a| a.outage_id == "out-103-1"),
            "expected out-103-1 missed alert, got: {:?}",
            report.missed_alerts
        );
    }

    #[tokio::test]
    async fn rca_maintenance_audit_classifies_windows_and_recommendations() {
        use crate::api::rca_models::MaintenanceAction;

        let svc = mock_service();
        let report = svc
            .audit_maintenance(None, Some(30), None)
            .await
            .expect("maintenance audit");

        assert!(!report.active_windows.is_empty());
        assert!(!report.upcoming_windows.is_empty());
        assert!(!report.recurring_windows.is_empty());
        assert!(!report.stale_expired_windows.is_empty());
        assert!(
            report
                .suppressed_outages
                .iter()
                .any(|s| s.outage_id == "out-104-1" && s.alert_suppressed && s.broad_window_risk),
            "expected suppressed & broad window overlap on out-104-1, got: {:?}",
            report.suppressed_outages
        );
        assert!(
            report
                .recommendations
                .iter()
                .any(|r| r.action == MaintenanceAction::DeleteStale),
            "expected DELETE_STALE recommendation"
        );
        assert!(
            report
                .recommendations
                .iter()
                .any(|r| r.action == MaintenanceAction::ModifyWindow),
            "expected MODIFY_WINDOW recommendation"
        );
        assert!(
            report
                .recommendations
                .iter()
                .any(|r| r.action == MaintenanceAction::CreateNew
                    && r.target_monitor_id.as_deref() == Some("mon-103")),
            "expected CREATE_NEW recommendation for mon-103 recurring outages"
        );
    }

    #[tokio::test]
    async fn rca_graceful_degradation_collects_warnings_on_404() {
        let app = Router::new()
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitors":[{"monitor_id":"m-1","name":"App","type":"URL","status":1,"response_time":120}]}}"#,
                    )
                }),
            )
            .route(
                "/api/monitors",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/monitor_groups",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/{*rest}",
                get(|| async { (StatusCode::NOT_FOUND, r#"{"code":404,"message":"not found"}"#) }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::Com,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        let audit = svc
            .audit_alerting_config(None, Some(30), None)
            .await
            .expect("alerting audit degrades gracefully");
        assert!(
            audit.warnings.len() >= 4,
            "expected warnings for 404 endpoints, got: {:?}",
            audit.warnings
        );

        let maint = svc
            .audit_maintenance(None, Some(30), None)
            .await
            .expect("maintenance audit degrades gracefully");
        assert!(!maint.warnings.is_empty());

        server_handle.abort();
    }

    #[tokio::test]
    async fn rca_dependency_impact_mock_and_auto_outage_discovery() {
        let svc = mock_service();

        let dep = svc
            .get_dependency_impact("mon-103", None, None)
            .await
            .expect("dependency impact for mon-103");
        assert_eq!(dep.addm_status, "to_be_added_later");
        assert_eq!(dep.source_used, vec!["monitor_config".to_string()]);
        assert!(dep.warnings.is_empty());

        let dep_cloud = svc
            .get_dependency_impact("mon-103", Some("cloud"), None)
            .await
            .expect("explicit cloud dependency impact for mon-103");
        assert!(
            dep_cloud
                .source_used
                .contains(&"dependency_tree".to_string())
        );

        let dep_server = svc
            .get_dependency_impact("mon-106", None, None)
            .await
            .expect("dependency impact for server mon-106");
        assert!(
            dep_server
                .source_used
                .contains(&"dependency_tree".to_string())
        );
        assert_eq!(dep.blast_radius_count, 4);
        assert!(dep.affected_count >= 2);
        assert!(
            dep.dependent_monitors
                .iter()
                .any(|d| d.monitor_id == "mon-101" && d.relation == "dependency")
        );
        assert!(
            dep_cloud
                .dependent_monitors
                .iter()
                .any(|d| d.monitor_id == "mon-101" && d.relation == "upstream")
        );
        assert!(
            dep.affected_monitors
                .iter()
                .any(|d| d.monitor_id == "mon-104")
        );
        assert!(
            dep.affected_monitors
                .iter()
                .any(|d| d.monitor_id == "mon-107")
        );

        let apm = svc
            .get_dependency_impact("mon-103", Some("apm"), None)
            .await
            .expect("explicit apm source");
        assert!(apm.source_used.contains(&"apm_service_maps".to_string()));
        assert!(
            apm.dependent_monitors
                .iter()
                .any(|d| d.monitor_id == "mon-105")
        );

        let net = svc
            .get_dependency_impact("mon-111", Some("network"), None)
            .await
            .expect("explicit network source");
        assert_eq!(net.source_used, vec!["network_layer2_map".to_string()]);
        assert!(
            net.dependent_monitors
                .iter()
                .any(|d| d.monitor_id == "mon-110" || d.monitor_id == "mon-101")
        );

        let invalid = svc
            .get_dependency_impact("mon-103", Some("unknown_source"), None)
            .await;
        assert!(matches!(invalid, Err(AppError::InvalidArgument(_))));

        // Subtask 1 + Subtask 2 integration: auto-discover dependents when empty
        let auto_outages = svc
            .analyze_outage_patterns("mon-103", &[], Some(30), Some(true), None)
            .await
            .expect("outage patterns with auto-discovered dependents");
        assert!(
            auto_outages
                .cascading_correlations
                .iter()
                .any(|c| c.dependent_monitor_id == "mon-104"),
            "expected mon-104 auto-discovered cascading correlation, got: {:?}",
            auto_outages.cascading_correlations
        );
    }

    #[tokio::test]
    async fn rca_dependency_multi_source_auto_routing_via_axum() {
        let apm_hits = Arc::new(AtomicUsize::new(0));
        let net_hits = Arc::new(AtomicUsize::new(0));
        let dep_fallback_hits = Arc::new(AtomicUsize::new(0));

        let apm_hits_c = Arc::clone(&apm_hits);
        let net_hits_c = Arc::clone(&net_hits);
        let dep_hits_c = Arc::clone(&dep_fallback_hits);

        let app = Router::new()
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitors":[
                            {"monitor_id":"apm-1","name":"Checkout APM","type":"APM_INSIGHT","status":0,"response_time":950},
                            {"monitor_id":"net-1","name":"Core Switch","type":"NETWORK_ROUTER","status":2,"response_time":45},
                            {"monitor_id":"k8s-1","name":"Prod Cluster","type":"K8S_CLUSTER","status":1,"response_time":22},
                            {"monitor_id":"db-1","name":"Orders DB","type":"POSTGRES","status":3,"response_time":510}
                        ]}}"#,
                    )
                }),
            )
            .route(
                "/api/monitors",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/monitor_groups",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/apm/service_maps/apm-1",
                get(move || {
                    let c = Arc::clone(&apm_hits_c);
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":{"nodes":[{"service_id":"db-1"}]}}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/network/layer2_map/net-1",
                get(move || {
                    let c = Arc::clone(&net_hits_c);
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":{"nodes":[{"node_id":"k8s-1"}]}}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/monitors/dependency_tree/k8s-1",
                get(|| async { (StatusCode::NOT_FOUND, r#"{"code":404,"message":"not found"}"#) }),
            )
            .route(
                "/api/dependency_tree/k8s-1",
                get(move || {
                    let c = Arc::clone(&dep_hits_c);
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":{"downstream":[{"monitor_id":"db-1"}]}}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/{*rest}",
                get(|| async { (StatusCode::NOT_FOUND, r#"{"code":404,"message":"not found"}"#) }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::Com,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        let apm_res = svc
            .get_dependency_impact("apm-1", Some("auto"), None)
            .await
            .expect("apm auto");
        assert_eq!(apm_hits.load(Ordering::SeqCst), 1);
        assert_eq!(apm_res.source_used, vec!["apm_service_maps".to_string()]);
        assert_eq!(apm_res.affected_count, 1);

        let net_res = svc
            .get_dependency_impact("net-1", Some("auto"), None)
            .await
            .expect("net auto");
        assert_eq!(net_hits.load(Ordering::SeqCst), 1);
        assert_eq!(net_res.source_used, vec!["network_layer2_map".to_string()]);

        let k8s_res = svc
            .get_dependency_impact("k8s-1", Some("auto"), None)
            .await
            .expect("k8s auto fallback");
        assert_eq!(dep_fallback_hits.load(Ordering::SeqCst), 1);
        assert_eq!(k8s_res.source_used, vec!["dependency_tree".to_string()]);
        assert_eq!(k8s_res.dependent_monitors[0].monitor_id, "db-1");

        server_handle.abort();
    }

    #[tokio::test]
    async fn rca_activity_attribution_and_conditional_azure_checks() {
        let svc = mock_service();

        let both = svc
            .analyze_activity_changes("mon-103", Some(24), None)
            .await
            .expect("mon-103 activity");
        assert_eq!(both.attribution, ChangeAttribution::BothInternalAndExternal);
        assert!(!both.azure_logs_checked);
        assert_eq!(both.azure_check_note, "Skipped: non-Azure monitor");
        assert!(!both.internal_changes.is_empty());
        assert!(!both.external_events.is_empty());

        let internal_only = svc
            .analyze_activity_changes("mon-104", Some(24), None)
            .await
            .expect("mon-104 activity");
        assert_eq!(internal_only.attribution, ChangeAttribution::InternalOurEnd);
        assert!(!internal_only.azure_logs_checked);

        let external_only = svc
            .analyze_activity_changes("mon-107", Some(72), None)
            .await
            .expect("mon-107 activity");
        assert_eq!(external_only.attribution, ChangeAttribution::ExternalEnd);
        assert!(!external_only.azure_logs_checked);

        let clean = svc
            .analyze_activity_changes("mon-101", Some(24), None)
            .await
            .expect("mon-101 activity");
        assert_eq!(clean.attribution, ChangeAttribution::NoCorrelatedChange);
        assert!(!clean.azure_logs_checked);

        // Live wire verification: Azure Activity Logs is skipped for URL monitor and called for AZURE_VM
        let azure_hits = Arc::new(AtomicUsize::new(0));
        let azure_hits_c = Arc::clone(&azure_hits);

        let app = Router::new()
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitors":[
                            {"monitor_id":"web-1","name":"Web App","type":"URL","status":0,"last_polled_time":"2026-12-09T12:50:00Z"},
                            {"monitor_id":"az-vm-1","name":"Azure API VM","type":"AZURE_VM","status":0,"last_polled_time":"2026-12-09T12:50:00Z"}
                        ]}}"#,
                    )
                }),
            )
            .route(
                "/api/monitors",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/monitor_groups",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/reports/outage/az-vm-1",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitor_id":"az-vm-1","outages":[{"outage_id":"out-az","start_time":"2026-12-09T12:40:00Z","duration":"5m"}]}}"#,
                    )
                }),
            )
            .route(
                "/api/audit_logs",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":{"audit_logs":[]}}"#) }),
            )
            .route(
                "/api/reports/events",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":{"events":[]}}"#) }),
            )
            .route(
                "/api/azure/activity_logs",
                get(move || {
                    let c = Arc::clone(&azure_hits_c);
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":{"activity_logs":[{"event_id":"az-99","timestamp":"2026-12-09T12:35:00Z","monitor_id":"az-vm-1","operation_name":"Microsoft.Compute/virtualMachines/restart/action","caller":"azure-fabric","description":"Host maintenance restart"}]}}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/{*rest}",
                get(|| async { (StatusCode::NOT_FOUND, r#"{"code":404,"message":"not found"}"#) }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::Com,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        let non_az = svc
            .analyze_activity_changes("web-1", Some(24), None)
            .await
            .expect("non-azure");
        assert_eq!(azure_hits.load(Ordering::SeqCst), 0);
        assert!(!non_az.azure_logs_checked);
        assert_eq!(non_az.azure_check_note, "Skipped: non-Azure monitor");

        let az = svc
            .analyze_activity_changes("az-vm-1", Some(24), None)
            .await
            .expect("azure");
        assert_eq!(azure_hits.load(Ordering::SeqCst), 1);
        assert!(az.azure_logs_checked);
        assert_eq!(az.attribution, ChangeAttribution::ExternalEnd);
        assert_eq!(az.azure_activity_events.len(), 1);

        server_handle.abort();
    }

    #[tokio::test]
    async fn live_audit_logs_omits_hours_and_third_party_services_primary_with_dependency_resource_ids()
     {
        let tp_services_hits = Arc::new(AtomicUsize::new(0));
        let tp_legacy_hits = Arc::new(AtomicUsize::new(0));
        let audit_saw_hours = Arc::new(AtomicUsize::new(0));

        let tp_services_hits_c = Arc::clone(&tp_services_hits);
        let tp_legacy_hits_c = Arc::clone(&tp_legacy_hits);
        let audit_saw_hours_c = Arc::clone(&audit_saw_hours);

        let now_str = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let old_str = (Utc::now() - Duration::hours(96))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();

        let audit_payload = format!(
            r#"{{"code":0,"message":"success","data":{{"audit_logs":[
                {{"audit_id":"aud-fresh","timestamp":"{now_str}","action":"UPDATE_MONITOR","resource_id":"web-1","performed_by":"sre@acme.io","description":"Updated timeout"}},
                {{"audit_id":"aud-stale","timestamp":"{old_str}","action":"UPDATE_MONITOR","resource_id":"web-1","performed_by":"sre@acme.io","description":"Old update outside 24h window"}}
            ]}}}}"#
        );

        let app = Router::new()
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitors":[
                            {"monitor_id":"web-1","name":"Checkout URL","type":"URL","status":2,"duration":"15m","outage_reason":"Keyword check mismatch"},
                            {"monitor_id":"db-1","name":"Orders DB","type":"SERVER","status":3,"response_time":480}
                        ]}}"#,
                    )
                }),
            )
            .route(
                "/api/monitors",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":[
                            {"monitor_id":"web-1","display_name":"Checkout URL","type":"URL","dependency_resource_ids":["db-1"],"threshold_profile_id":"tp-1","notification_profile_id":"np-1","user_group_ids":["ug-1"]},
                            {"monitor_id":"db-1","display_name":"Orders DB","type":"SERVER","threshold_profile_id":"tp-1","notification_profile_id":"np-1","user_group_ids":["ug-1"]}
                        ]}"#,
                    )
                }),
            )
            .route(
                "/api/monitors/web-1",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitor_id":"web-1","display_name":"Checkout URL","type":"URL","dependency_resource_ids":["db-1"]}}"#,
                    )
                }),
            )
            .route(
                "/api/monitor_groups",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/audit_logs",
                get(move |RawQuery(q): RawQuery| {
                    let saw = Arc::clone(&audit_saw_hours_c);
                    let payload = audit_payload.clone();
                    async move {
                        if q.as_deref().unwrap_or("").contains("hours=") {
                            saw.fetch_add(1, Ordering::SeqCst);
                            return (
                                StatusCode::BAD_REQUEST,
                                r#"{"error_code":1107,"message":"An extra parameter hours found in your request."}"#.to_string(),
                            );
                        }
                        (StatusCode::OK, payload)
                    }
                }),
            )
            .route(
                "/api/third_party_services",
                get(move || {
                    let c = Arc::clone(&tp_services_hits_c);
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":[{"service_id":"tp-slack","name":"Ops Slack","type":"SLACK","status":1,"mapped_notification_profiles":["np-1"]}]}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/thirdparty_integrations",
                get(move || {
                    let c = Arc::clone(&tp_legacy_hits_c);
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        (StatusCode::NOT_FOUND, r#"{"code":404,"message":"not found"}"#)
                    }
                }),
            )
            .route(
                "/api/threshold_profiles",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[{"profile_id":"tp-1","profile_name":"Default"}]}"#) }),
            )
            .route(
                "/api/notification_profiles",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[{"profile_id":"np-1","profile_name":"Ops","notify_email":true}]}"#) }),
            )
            .route(
                "/api/user_groups",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[{"user_group_id":"ug-1","display_name":"SRE","email_ids":["sre@acme.io"]}]}"#) }),
            )
            .route(
                "/api/reports/outages/web-1",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":{"monitor_id":"web-1","outages":[]}}"#) }),
            )
            .route(
                "/api/reports/outages/db-1",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":{"monitor_id":"db-1","outages":[]}}"#) }),
            )
            .route(
                "/api/reports/events",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":{"events":[]}}"#) }),
            )
            .route(
                "/api/{*rest}",
                get(|| async { (StatusCode::NOT_FOUND, r#"{"code":404,"message":"not found"}"#) }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::In,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        // 1. Audit logs omits `hours` and filters stale entries in Rust
        let act = svc
            .analyze_activity_changes("web-1", Some(24), None)
            .await
            .expect("activity changes");
        assert_eq!(audit_saw_hours.load(Ordering::SeqCst), 0);
        assert_eq!(act.internal_changes.len(), 1);
        assert_eq!(act.internal_changes[0].event_id, "aud-fresh");

        // 2. /third_party_services is queried first without hitting legacy 404 route
        let alert_audit = svc
            .audit_alerting_config(None, Some(30), None)
            .await
            .expect("alerting audit");
        assert_eq!(tp_services_hits.load(Ordering::SeqCst), 1);
        assert_eq!(tp_legacy_hits.load(Ordering::SeqCst), 0);
        assert!(
            !alert_audit
                .warnings
                .iter()
                .any(|w| w.contains("thirdparty_integrations")),
            "unexpected third-party warning: {:?}",
            alert_audit.warnings
        );

        // 3. dependency_resource_ids merges into get_dependency_impact with zero 404 warnings on web monitors
        let deps = svc
            .get_dependency_impact("web-1", Some("auto"), None)
            .await
            .expect("dependency impact");
        assert!(deps.source_used.contains(&"monitor_config".to_string()));
        assert!(
            deps.warnings.is_empty(),
            "unexpected warnings: {:?}",
            deps.warnings
        );
        assert_eq!(deps.blast_radius_count, 1);
        assert_eq!(deps.affected_count, 1);
        assert_eq!(deps.dependent_monitors[0].monitor_id, "db-1");

        // 4. Trouble-state inclusion in analyze_outage_patterns when 0 Down outages exist
        let patterns = svc
            .analyze_outage_patterns("web-1", &[], Some(30), Some(false), None)
            .await
            .expect("trouble state patterns");
        assert_eq!(patterns.total_outages, 0);
        assert!(patterns.probable_root_cause.contains("Trouble"));
        assert!(
            patterns
                .probable_root_cause
                .contains("Keyword check mismatch")
        );
        assert!(
            patterns
                .patterns
                .iter()
                .any(|p| p.pattern_type == "active_non_down_state")
        );

        server_handle.abort();
    }

    #[test]
    fn automation_kb_recommendations_cover_monitor_types() {
        let mk = |mtype: &str, status: MonitorStatus, reason: Option<&str>| MonitorRecord {
            monitor_id: "m-1".to_string(),
            name: format!("Sample {mtype}"),
            monitor_type: mtype.to_string(),
            status,
            status_code: status.code(),
            response_time_ms: None,
            last_polled: None,
            duration: None,
            group_ids: Vec::new(),
            group_names: Vec::new(),
            outage_reason: reason.map(ToOwned::to_owned),
            target: None,
        };

        assert!(
            automation_kb::recommend_for_monitor(&mk(
                "RESTAPI",
                MonitorStatus::Down,
                Some("HTTP 502")
            ))
            .iter()
            .any(|r| r.template_id == "kb-url-webhook-diag")
        );
        assert!(
            automation_kb::recommend_for_monitor(&mk(
                "WEBSITEDEFACEMENT",
                MonitorStatus::Trouble,
                None
            ))
            .iter()
            .any(|r| r.template_id == "kb-defacement-lockdown")
        );
        assert!(
            automation_kb::recommend_for_monitor(&mk("SERVER", MonitorStatus::Critical, None))
                .iter()
                .any(|r| r.template_id == "kb-server-service-restart")
        );
        assert!(
            automation_kb::recommend_for_monitor(&mk("K8S_CLUSTER", MonitorStatus::Trouble, None))
                .iter()
                .any(|r| r.template_id == "kb-k8s-pod-recycle")
        );
        assert!(
            automation_kb::recommend_for_monitor(&mk("AZURE_VM", MonitorStatus::Down, None))
                .iter()
                .any(|r| r.template_id == "kb-azure-vm-action")
        );
        assert!(
            automation_kb::recommend_for_monitor(&mk("AWS_EC2", MonitorStatus::Down, None))
                .iter()
                .any(|r| r.template_id == "kb-aws-ec2-action")
        );
        assert!(
            automation_kb::recommend_for_monitor(&mk("APM_INSIGHT", MonitorStatus::Trouble, None))
                .iter()
                .any(|r| r.template_id == "kb-apm-thread-dump")
        );
        assert!(
            automation_kb::recommend_for_monitor(&mk("NETWORK_ROUTER", MonitorStatus::Down, None))
                .iter()
                .any(|r| r.template_id == "kb-network-trap-webhook")
        );
        assert!(
            automation_kb::recommend_for_monitor(&mk("SSL_CERT", MonitorStatus::Trouble, None))
                .iter()
                .any(|r| r.template_id == "kb-ssl-renew-webhook")
        );
    }

    #[tokio::test]
    async fn apply_it_automation_strict_safety_guardrail_and_write_scope_error() {
        let write_hits = Arc::new(AtomicUsize::new(0));
        let force_403 = Arc::new(AtomicUsize::new(0));

        let write_hits_post = Arc::clone(&write_hits);
        let force_403_post = Arc::clone(&force_403);
        let write_hits_put = Arc::clone(&write_hits);

        let app = Router::new()
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitors":[{"monitor_id":"m-1","name":"App API","type":"RESTAPI","status":0}]}}"#,
                    )
                }),
            )
            .route(
                "/api/monitors",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":[{"monitor_id":"m-1","display_name":"App API","type":"RESTAPI","action_ids":["act-existing"]}]}"#,
                    )
                }),
            )
            .route(
                "/api/monitors/m-1",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitor_id":"m-1","display_name":"App API","type":"RESTAPI","action_ids":["act-existing"]}}"#,
                    )
                })
                .put(move || {
                    let c = Arc::clone(&write_hits_put);
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":{"monitor_id":"m-1","updated":true}}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/monitor_groups",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/it_automation",
                post(move || {
                    let c = Arc::clone(&write_hits_post);
                    let block = Arc::clone(&force_403_post);
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        if block.load(Ordering::SeqCst) > 0 {
                            return (
                                StatusCode::FORBIDDEN,
                                r#"{"error_code":403,"message":"Insufficient OAuth scope"}"#,
                            );
                        }
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":{"action_id":"act-new-77","action_name":"Auto Webhook"}}"#,
                        )
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::In,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        let targets = vec!["m-1".to_string()];

        // 1. Default (None, None), (false, false), and (true, true) MUST execute 0 HTTP writes
        for (dry, conf) in [
            (None, None),
            (Some(false), Some(false)),
            (Some(true), Some(true)),
        ] {
            let preview = svc
                .apply_it_automation(
                    "create",
                    &targets,
                    None,
                    Some("Auto Webhook"),
                    Some("Invoke REST API / Webhook"),
                    None,
                    dry,
                    conf,
                )
                .await
                .expect("dry run succeeds");
            assert!(!preview.executed);
            assert_eq!(preview.planned_requests.len(), 2);
            assert!(preview.mapped_monitors.is_empty());
        }
        assert_eq!(write_hits.load(Ordering::SeqCst), 0);

        // 2. Reuse with dry_run=false AND confirm=true executes PUT /monitors/m-1
        let reused = svc
            .apply_it_automation(
                "reuse",
                &targets,
                Some("act-reuse-1"),
                None,
                None,
                None,
                Some(false),
                Some(true),
            )
            .await
            .expect("reuse executes");
        assert!(reused.executed);
        assert_eq!(write_hits.load(Ordering::SeqCst), 1);
        assert_eq!(reused.mapped_monitors, vec!["m-1".to_string()]);

        // 3. Create with dry_run=false AND confirm=true executes POST + PUT
        let created = svc
            .apply_it_automation(
                "create",
                &targets,
                None,
                Some("Auto Webhook"),
                Some("Invoke REST API / Webhook"),
                None,
                Some(false),
                Some(true),
            )
            .await
            .expect("create executes");
        assert!(created.executed);
        assert_eq!(created.automation_id.as_deref(), Some("act-new-77"));
        assert_eq!(write_hits.load(Ordering::SeqCst), 3);

        // 4. 403 on write maps cleanly to InsufficientWriteScope with `s247 auth login --write --dc in`
        force_403.store(1, Ordering::SeqCst);
        let err = svc
            .apply_it_automation(
                "create",
                &targets,
                None,
                Some("Auto Webhook"),
                Some("2"),
                None,
                Some(false),
                Some(true),
            )
            .await
            .expect_err("403 returns InsufficientWriteScope");
        let msg = err.to_string();
        assert!(
            matches!(err, AppError::InsufficientWriteScope { .. }),
            "expected InsufficientWriteScope, got: {err:?}"
        );
        assert!(
            msg.contains("s247 auth login --write --dc in"),
            "got: {msg}"
        );

        server_handle.abort();
    }

    #[tokio::test]
    async fn run_full_rca_fans_out_concurrently_and_survives_partial_failures() {
        let mock_svc = mock_service();
        let full = mock_svc
            .run_full_rca("mon-103", Some(30), Some(24), None)
            .await
            .expect("mock full rca");
        assert_eq!(full.monitor.monitor_id, "mon-103");
        assert!(full.dependency_impact.is_some());
        assert!(full.outage_patterns.is_some());
        assert!(full.alerting_audit.is_some());
        assert!(full.activity_attribution.is_some());
        assert!(full.maintenance_audit.is_some());
        assert!(full.automation_audit.is_some());
        assert!(!full.executive_summary.is_empty());
        assert!(!full.recommended_next_actions.is_empty());

        // Verify partial 404 sub-endpoints degrade cleanly into warnings without failing run_full_rca
        let app = Router::new()
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitors":[{"monitor_id":"m-1","name":"App","type":"URL","status":1,"response_time":110}]}}"#,
                    )
                }),
            )
            .route(
                "/api/monitors",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/monitor_groups",
                get(|| async { (StatusCode::OK, r#"{"code":0,"message":"success","data":[]}"#) }),
            )
            .route(
                "/api/{*rest}",
                get(|| async { (StatusCode::NOT_FOUND, r#"{"code":404,"message":"not found"}"#) }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::Com,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let live_svc = Site24x7Service::new(client);

        let degraded = live_svc
            .run_full_rca("m-1", Some(30), Some(24), None)
            .await
            .expect("full rca degrades gracefully on 404s");
        assert!(!degraded.warnings.is_empty());
        assert!(degraded.automation_audit.is_some());
        assert!(
            !degraded
                .automation_audit
                .expect("auto")
                .recommended_missing_from_kb
                .is_empty()
        );

        server_handle.abort();
    }

    #[tokio::test]
    async fn live_report_fixes_and_single_monitor_commands_skip_monitor_groups() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let monitor_groups_hits = Arc::new(AtomicUsize::new(0));
        let mg_hits_clone = Arc::clone(&monitor_groups_hits);

        let app = Router::new()
            .route(
                "/api/monitor_groups",
                get(move || {
                    let hits = Arc::clone(&mg_hits_clone);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":[{"group_id":"77012000000004538","display_name":"Prod Group","monitors":["77012000000004049"]}]}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/monitors/77012000000004049",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitor_id":"77012000000004049","display_name":"Live Web","type":"URL","status":1,"response_time":197}}"#,
                    )
                }),
            )
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitors":[{"monitor_id":"77012000000004049","name":"Live Web","type":"URL","status":1,"response_time":197}]}}"#,
                    )
                }),
            )
            .route(
                "/api/reports/availability_summary/group/77012000000004538",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"info":{"resource_name":"Prod Group","resource_type":1,"resource_type_name":"Group"},"summary_details":{"availability_percentage":"99.98","downtime_percentage":"0.02","downtime_duration":12,"down_count":1,"mttr":12,"mtbf":1000}}}"#,
                    )
                }),
            )
            .route(
                "/api/reports/summary/77012000000004049",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"info":{"resource_name":"Live Web","resource_type":"URL"},"summary_details":{"availability_percentage":100.0,"downtime_duration":0,"down_count":0},"performance_details":[{"attribute_label":"Response Time (ms)","attribute_name":"RESPONSETIME","attribute_value":342.0}]}}"#,
                    )
                }),
            )
            .route(
                "/api/reports/log_reports/77012000000004049",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"report":[{"location_id":"106","response_time":"197","collection_time":"2026-12-10T15:43:48+0530","availability":"1","reason":"-"}]}}"#,
                    )
                }),
            )
            .route(
                "/api/location_template",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"locations":[{"location_id":"106","display_name":"Chennai - IN"}]}}"#,
                    )
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "test-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::In,
                scopes: vec!["Site24x7.Reports.Read".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        // 1. Single-monitor commands (`get_monitor`, `get_summary_report`, `get_poll_logs`) must NOT hit `/monitor_groups`
        let mon = svc
            .get_monitor("77012000000004049")
            .await
            .expect("get monitor");
        assert_eq!(mon.summary.name, "Live Web");
        assert_eq!(monitor_groups_hits.load(Ordering::SeqCst), 0);

        let summary = svc
            .get_summary_report("77012000000004049", ReportPeriod::Last24Hours)
            .await
            .expect("summary report");
        assert_eq!(summary.avg_response_time_ms, Some(342.0));
        assert_eq!(summary.outage_count, 0);
        assert_eq!(monitor_groups_hits.load(Ordering::SeqCst), 0);

        let logs = svc
            .get_poll_logs("77012000000004049", None, 5)
            .await
            .expect("poll logs");
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].location, "Chennai - IN");
        assert_eq!(logs[0].response_time_ms, Some(197.0));
        assert_eq!(monitor_groups_hits.load(Ordering::SeqCst), 0);

        // 2. Group availability report normalizes type to "GROUP" (never numeric "1")
        let avail = svc
            .get_availability_report(
                "77012000000004538",
                ReportPeriod::Last7Days,
                AvailabilitySortField::Name,
                SortOrder::Asc,
                None,
            )
            .await
            .expect("group availability");
        assert_eq!(avail.len(), 1);
        assert_eq!(avail[0].monitor_name, "Prod Group");
        assert_eq!(avail[0].monitor_type, "GROUP");

        server_handle.abort();
    }

    #[tokio::test]
    async fn http_429_retries_with_retry_after_and_401_refreshes_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration as StdDuration;

        let rate_hits = Arc::new(AtomicUsize::new(0));
        let rate_hits_clone = Arc::clone(&rate_hits);

        let unauth_hits = Arc::new(AtomicUsize::new(0));
        let unauth_hits_clone = Arc::clone(&unauth_hits);

        let html_hits = Arc::new(AtomicUsize::new(0));
        let html_hits_clone = Arc::clone(&html_hits);

        let refresh_hits = Arc::new(AtomicUsize::new(0));
        let refresh_hits_clone = Arc::clone(&refresh_hits);

        let app = Router::new()
            .route(
                "/oauth/token",
                post(move || {
                    let hits = Arc::clone(&refresh_hits_clone);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"access_token":"fresh-token","expires_in":3600,"token_type":"Zoho-oauthtoken"}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/rate_test",
                get(move || {
                    let hits = Arc::clone(&rate_hits_clone);
                    async move {
                        let n = hits.fetch_add(1, Ordering::SeqCst);
                        if n < 2 {
                            (
                                StatusCode::TOO_MANY_REQUESTS,
                                [("Retry-After", "0")],
                                r#"{"error_code":429,"message":"rate limit"}"#,
                            )
                        } else {
                            (
                                StatusCode::OK,
                                [("Retry-After", "0")],
                                r#"{"code":0,"message":"success","data":{"ok":true}}"#,
                            )
                        }
                    }
                }),
            )
            .route(
                "/api/auth_retry",
                get(move |headers: HeaderMap| {
                    let hits = Arc::clone(&unauth_hits_clone);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        let authz = headers
                            .get("Authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        if authz == "Zoho-oauthtoken fresh-token" {
                            (
                                StatusCode::OK,
                                r#"{"code":0,"message":"success","data":{"refreshed":true}}"#,
                            )
                        } else {
                            (
                                StatusCode::UNAUTHORIZED,
                                r#"{"error_code":1001,"message":"Invalid OAuth token"}"#,
                            )
                        }
                    }
                }),
            )
            .route(
                "/api/html_401",
                get(move || {
                    let hits = Arc::clone(&html_hits_clone);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::UNAUTHORIZED,
                            [("Content-Type", "text/html")],
                            "<html><body>Unauthorized Access</body></html>",
                        )
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "stale-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::In,
                scopes: vec!["Site24x7.Admin.Read".to_string()],
            },
        };
        let cfg = AppConfig {
            client_id: Some("cid".to_string()),
            client_secret: Some("csec".to_string()),
            dc: DataCenter::In,
            ..Default::default()
        };
        let auth = Arc::new(
            AuthManager::with_store(cfg, Box::new(store))
                .expect("auth")
                .with_token_url_override(format!("http://{addr}/oauth/token")),
        );
        let client = Site24x7Client::live_with_cache_path(
            Arc::clone(&auth),
            format!("http://{addr}/api"),
            false,
            None,
        )
        .expect("client")
        .with_retry_base_delay(StdDuration::from_millis(5));

        // 1. 429 retries cleanly up to success
        let rate_data: serde_json::Value = client.get("/rate_test").await.expect("429 recovers");
        assert_eq!(rate_data["ok"], true);
        assert_eq!(rate_hits.load(Ordering::SeqCst), 3);

        // 2. HTML 401 ("Unauthorized Access") must NOT trigger token refresh or retry
        let html_err = client
            .get::<serde_json::Value>("/html_401")
            .await
            .expect_err("html 401 fails immediately");
        assert!(matches!(html_err, AppError::HttpStatus { status: 401, .. }));
        assert_eq!(html_hits.load(Ordering::SeqCst), 1);
        assert_eq!(refresh_hits.load(Ordering::SeqCst), 0);

        // 3. JSON 401 refreshes token once and retries cleanly
        let retry_data: serde_json::Value = client
            .get("/auth_retry")
            .await
            .expect("json 401 recovers via refresh");
        assert_eq!(retry_data["refreshed"], true);
        assert_eq!(unauth_hits.load(Ordering::SeqCst), 2);
        assert_eq!(refresh_hits.load(Ordering::SeqCst), 1);

        server_handle.abort();
    }

    #[tokio::test]
    async fn apply_it_automation_merges_full_monitor_config_and_delete_unmaps() {
        use axum::routing::delete;
        use tokio::sync::Mutex as TokioMutex;

        let captured_posts: Arc<TokioMutex<Vec<(String, String, serde_json::Value)>>> =
            Arc::new(TokioMutex::new(Vec::new()));
        let posts_clone = Arc::clone(&captured_posts);
        let captured_puts: Arc<TokioMutex<Vec<(String, serde_json::Value)>>> =
            Arc::new(TokioMutex::new(Vec::new()));
        let puts_clone = Arc::clone(&captured_puts);
        let delete_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let delete_clone = Arc::clone(&delete_hits);

        let monitor_json = Arc::new(TokioMutex::new(serde_json::json!({
            "monitor_id": "m-900",
            "display_name": "Checkout Web",
            "type": "URL",
            "website": "https://example.com",
            "check_frequency": "5",
            "location_profile_id": "loc-1",
            "notification_profile_id": "np-1",
            "threshold_profile_id": "tp-1",
            "user_group_ids": ["ug-1"],
            "perform_automation": false,
            "action_ids": [{"action_id": "act-existing", "alert_type": 0}],
            "created_time": "2026-01-01T00:00:00Z",
            "last_polled_time": "2026-12-10T00:00:00Z",
            "status": 1
        })));
        let mon_get = Arc::clone(&monitor_json);
        let mon_put = Arc::clone(&monitor_json);

        let app = Router::new()
            .route(
                "/api/current_status",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":{"monitors":[{"monitor_id":"m-900","name":"Checkout Web","type":"URL","status":1,"response_time":120}]}}"#,
                    )
                }),
            )
            .route(
                "/api/it_automation",
                post(move |headers: HeaderMap, axum::Json(payload): axum::Json<serde_json::Value>| {
                    let posts = Arc::clone(&posts_clone);
                    async move {
                        let ct = headers
                            .get("content-type")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        let accept = headers
                            .get("accept")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        posts.lock().await.push((ct, accept, payload));
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":{"action_id":"act-new-9","action_name":"Restart Webhook","action_type":1}}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/monitors",
                get(|| async {
                    (
                        StatusCode::OK,
                        r#"{"code":0,"message":"success","data":[{"monitor_id":"m-900","display_name":"Checkout Web","type":"URL","action_ids":[{"action_id":"act-existing","alert_type":0},{"action_id":"act-new-9","alert_type":0}]}]}"#,
                    )
                }),
            )
            .route(
                "/api/monitors/m-900",
                get(move || {
                    let state = Arc::clone(&mon_get);
                    async move {
                        let doc = state.lock().await.clone();
                        (
                            StatusCode::OK,
                            serde_json::json!({"code": 0, "message": "success", "data": doc}).to_string(),
                        )
                    }
                })
                .put(move |headers: HeaderMap, axum::Json(payload): axum::Json<serde_json::Value>| {
                    let puts = Arc::clone(&puts_clone);
                    let state = Arc::clone(&mon_put);
                    async move {
                        let ct = headers
                            .get("content-type")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        puts.lock().await.push((ct, payload.clone()));
                        *state.lock().await = payload.clone();
                        (
                            StatusCode::OK,
                            serde_json::json!({"code": 0, "message": "success", "data": payload}).to_string(),
                        )
                    }
                }),
            )
            .route(
                "/api/it_automation/act-new-9",
                delete(move || {
                    let hits = Arc::clone(&delete_clone);
                    async move {
                        hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        (StatusCode::OK, r#"{"code":0,"message":"deleted","data":{}}"#)
                    }
                }),
            )
            .route(
                "/api/it_automation/act-existing",
                delete(move || {
                    async move { (StatusCode::OK, r#"{"code":0,"message":"deleted","data":{}}"#) }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let store = StaticTokenStore {
            bundle: TokenBundle {
                access_token: "write-token".to_string(),
                refresh_token: "test-refresh".to_string(),
                expires_at: Utc::now() + Duration::seconds(3600),
                dc: DataCenter::In,
                scopes: vec!["Site24x7.Operations.Create".to_string()],
            },
        };
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        let action_cfg = serde_json::json!({
            "action_url": "https://httpbin.org/post",
            "http_method": "POST",
            "timeout": 15
        });
        let applied = svc
            .apply_it_automation(
                "create",
                &["m-900".to_string()],
                None,
                Some("Restart Webhook"),
                Some("webhook"),
                Some(&action_cfg),
                Some(false),
                Some(true),
            )
            .await
            .expect("apply create");
        assert!(applied.executed);
        assert_eq!(applied.automation_id.as_deref(), Some("act-new-9"));
        assert_eq!(applied.mapped_monitors, vec!["m-900".to_string()]);

        let posts = captured_posts.lock().await;
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].0, "application/json;charset=UTF-8");
        assert_eq!(posts[0].1, "application/json; version=2.0");
        assert_eq!(posts[0].2["action_name"], "Restart Webhook");
        assert_eq!(posts[0].2["action_type"], 1);
        assert_eq!(posts[0].2["action_url"], "https://httpbin.org/post");
        assert_eq!(posts[0].2["action_method"], "P");
        assert_eq!(posts[0].2["action_timeout"], 15);
        assert!(posts[0].2.get("http_method").is_none());
        assert!(posts[0].2.get("timeout").is_none());
        drop(posts);

        let puts = captured_puts.lock().await;
        assert_eq!(puts.len(), 1);
        assert_eq!(puts[0].0, "application/json;charset=UTF-8");
        let put_body = &puts[0].1;
        assert_eq!(put_body["display_name"], "Checkout Web");
        assert_eq!(put_body["website"], "https://example.com");
        assert_eq!(put_body["location_profile_id"], "loc-1");
        assert_eq!(put_body["perform_automation"], true);
        assert!(put_body.get("monitor_id").is_none());
        assert!(put_body.get("created_time").is_none());
        assert!(put_body.get("last_polled_time").is_none());
        assert!(put_body.get("status").is_none());
        let action_ids = put_body["action_ids"].as_array().expect("action_ids");
        assert_eq!(action_ids.len(), 2);
        drop(puts);

        // Now delete_it_automation should unmap from m-900 via PUT and DELETE /it_automation/act-new-9
        let deleted = svc
            .delete_it_automation("act-new-9", &[], Some(false), Some(true))
            .await
            .expect("delete automation");
        assert!(deleted.executed);
        assert_eq!(deleted.mapped_monitors, vec!["m-900".to_string()]);
        assert_eq!(delete_hits.load(std::sync::atomic::Ordering::SeqCst), 1);

        let puts = captured_puts.lock().await;
        assert_eq!(puts.len(), 2);
        let remaining_actions = puts[1].1["action_ids"].as_array().expect("remaining");
        assert_eq!(remaining_actions.len(), 1);
        assert_eq!(remaining_actions[0]["action_id"], "act-existing");
        drop(puts);

        // Removing the final action_id must omit `action_ids` completely and restore `perform_automation: false`
        let deleted_last = svc
            .delete_it_automation(
                "act-existing",
                &["m-900".to_string()],
                Some(false),
                Some(true),
            )
            .await
            .expect("delete last automation");
        assert!(deleted_last.executed);
        let puts = captured_puts.lock().await;
        assert_eq!(puts.len(), 3);
        assert!(puts[2].1.get("action_ids").is_none());
        assert_eq!(puts[2].1["perform_automation"], false);

        server_handle.abort();
    }

    #[tokio::test]
    async fn disk_fleet_cache_persists_across_processes_and_bypasses_on_refresh() {
        use axum::Router;
        use axum::http::StatusCode;
        use axum::routing::get;
        use chrono::{Duration, Utc};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::net::TcpListener;

        let status_hits = Arc::new(AtomicUsize::new(0));
        let status_hits_clone = Arc::clone(&status_hits);
        let mg_hits = Arc::new(AtomicUsize::new(0));
        let mg_hits_clone = Arc::clone(&mg_hits);

        let app = Router::new()
            .route(
                "/api/current_status",
                get(move || {
                    let hits = Arc::clone(&status_hits_clone);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":{"monitors":[{"monitor_id":"m-1","name":"Web","type":"URL","status":1,"response_time":42,"group_ids":["g-1"]}]}}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/monitor_groups",
                get(move || {
                    let hits = Arc::clone(&mg_hits_clone);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":[{"group_id":"g-1","display_name":"Prod","monitors":["m-1"]}]}"#,
                        )
                    }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let temp_root = std::env::temp_dir().join(format!(
            "s247-disk-cache-test-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let cache_dir = temp_root.join("cache");
        let monitors_cache_path = cache_dir.join("monitors_cache.json");

        let make_service = |bypass: bool| {
            let store = StaticTokenStore {
                bundle: TokenBundle {
                    access_token: "test-token".to_string(),
                    refresh_token: "test-refresh".to_string(),
                    expires_at: Utc::now() + Duration::seconds(3600),
                    dc: DataCenter::In,
                    scopes: vec!["Site24x7.Reports.Read".to_string()],
                },
            };
            let auth = Arc::new(
                AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"),
            );
            let client = Site24x7Client::live_with_cache_path(
                auth,
                format!("http://{addr}/api"),
                false,
                Some(monitors_cache_path.clone()),
            )
            .expect("client")
            .with_bypass_disk_cache(bypass);
            Site24x7Service::new(client)
        };

        // Process 1: Cold run fetches HTTP once and populates 30s disk cache
        let svc1 = make_service(false);
        let ov1 = svc1
            .get_dashboard_overview(false, None, Some(false))
            .await
            .expect("cold overview");
        assert!(!ov1.cache_hit);
        assert_eq!(ov1.total_monitors, 1);
        assert_eq!(status_hits.load(Ordering::SeqCst), 1);
        assert_eq!(mg_hits.load(Ordering::SeqCst), 1);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(&cache_dir)
                .expect("dir meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
        }

        // Process 2 (brand new Site24x7Service): Warm disk cache hits with 0 HTTP requests!
        let svc2 = make_service(false);
        let ov2 = svc2
            .get_dashboard_overview(false, None, Some(false))
            .await
            .expect("warm overview");
        assert!(ov2.cache_hit);
        assert_eq!(ov2.total_monitors, 1);
        assert_eq!(status_hits.load(Ordering::SeqCst), 1);
        assert_eq!(mg_hits.load(Ordering::SeqCst), 1);

        // Process 3 with --refresh bypass: performs fresh HTTP call
        let svc3 = make_service(true);
        let ov3 = svc3
            .get_dashboard_overview(false, None, Some(true))
            .await
            .expect("refresh overview");
        assert!(!ov3.cache_hit);
        assert_eq!(status_hits.load(Ordering::SeqCst), 2);
        assert_eq!(mg_hits.load(Ordering::SeqCst), 2);

        let _ = std::fs::remove_dir_all(&temp_root);
        server_handle.abort();
    }

    #[tokio::test]
    async fn phase1_endpoints_mock_and_validation_and_1002_notes() {
        let svc = mock_service();

        // 1. Problems + Native RCA
        let probs = svc
            .inspect_problems(None, Some("prob-9001"), Some("mon-103"), None)
            .await
            .expect("inspect_problems");
        assert_eq!(probs.total_count, 2);
        assert!(probs.problem_detail.is_some());
        assert!(
            probs
                .native_monitor_rca
                .as_ref()
                .is_some_and(|r| r.available)
        );

        // 2. Anomalies
        let anom = svc
            .get_anomaly_insights(None)
            .await
            .expect("anomaly insights");
        assert_eq!(anom.counts.confirmed_count, 1);
        assert_eq!(anom.items.len(), 2);
        assert_eq!(anom.settings.len(), 1);

        // 3. Security Posture
        let sec = svc
            .get_security_posture(Some(30))
            .await
            .expect("security posture");
        assert_eq!(sec.total_ssl_certs, 2);
        assert_eq!(sec.expiring_soon_count, 1);
        assert_eq!(sec.overall_risk_level, "WARNING");

        // 4. Performance rankings, trend, busy hours, and segment_type=0 validation
        let err = svc
            .get_busy_hours_report("mon-103", None, Some(0))
            .await
            .expect_err("segment_type=0 must be rejected");
        assert!(matches!(err, AppError::InvalidArgument(_)));

        let rank_fleet = svc
            .get_performance_rankings(None, Some("URL"), None, Some(5), None)
            .await
            .expect("rankings fleet");
        assert!(rank_fleet.top_n.is_some());
        assert!(rank_fleet.bottom_n.is_some());

        let rank_mon = svc
            .get_performance_rankings(Some("mon-103"), None, None, None, Some(1))
            .await
            .expect("rankings monitor");
        assert!(rank_mon.trend.is_some());
        assert_eq!(
            rank_mon
                .busy_hours
                .as_ref()
                .and_then(|b| b.peak_bucket.as_ref())
                .map(|p| p.bucket),
            Some(14)
        );

        // 5. SLA Executive + Fleet Counts
        let sla = svc
            .get_sla_executive_report(Some("grp_prod_web"), None)
            .await
            .expect("sla executive");
        assert_eq!(sla.settings_count, 1);
        assert_eq!(
            sla.executive_summary.as_ref().map(|e| e.total_monitors),
            Some(2)
        );
        let counts = svc.get_fleet_status_counts().await.expect("fleet counts");
        assert_eq!(counts.total, 12);
        assert_eq!(counts.by_type.len(), 2);

        // 6. Org Context + Monitor Notes (populated for mon-103, empty for 1002 mon-101)
        let org = svc
            .get_org_context(Some("2099-12-15"), Some("mon-103"))
            .await
            .expect("org context");
        assert_eq!(org.tags_count, 1);
        assert_eq!(org.users_count, 1);
        assert_eq!(org.automation_logs_count, 1);
        assert_eq!(org.monitor_notes.len(), 1);

        let empty_notes = svc.get_monitor_notes_or_empty("mon-101").await;
        assert!(empty_notes.is_empty());

        // 7. Live axum 404 / error_code 1002 notes test
        let app = Router::new().route(
            "/api/monitors/notes/{id}",
            get(|| async {
                (
                    StatusCode::NOT_FOUND,
                    r#"{"error_code":1002,"message":"Data not found."}"#,
                )
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });
        let auth = Arc::new(
            AuthManager::with_store(
                AppConfig::default(),
                Box::new(StaticTokenStore {
                    bundle: TokenBundle {
                        access_token: "live-tok".to_string(),
                        refresh_token: "ref".to_string(),
                        expires_at: Utc::now() + Duration::minutes(30),
                        dc: DataCenter::Com,
                        scopes: vec![],
                    },
                }),
            )
            .expect("auth"),
        );
        let live_client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let live_svc = Site24x7Service::new(live_client);
        let notes = live_svc
            .get_monitor_notes_or_empty("77012000000004049")
            .await;
        assert!(notes.is_empty());
    }

    #[tokio::test]
    async fn ssl_expiring_a_plus_not_double_counted_as_weak_and_sla_rt_parses() {
        let app = Router::new()
            .route(
                "/api/reports/ssl_cert/all",
                get(|| async {
                    r#"{
                      "code": 0,
                      "message": "success",
                      "data": {
                        "ssl_cert_report": [
                          {
                            "host_name": "quotes.joanathan.in",
                            "grade": "A+",
                            "expire": "29",
                            "vuln": 0,
                            "status": 2
                          },
                          {
                            "host_name": "no-grade.example.com",
                            "grade": "-",
                            "expire": "90",
                            "vuln": 0,
                            "status": 1
                          }
                        ]
                      }
                    }"#
                }),
            )
            .route(
                "/api/reports/fqdn/ssl_domain_reports",
                get(|| async { r#"{"code":0,"message":"success","data":{"fqdn_details":[]}}"# }),
            )
            .route(
                "/api/reports/website_defacement/all",
                get(|| async {
                    r#"{"code":0,"message":"success","data":{"report_details":{"monitor_count":0,"total_links_count":0,"total_defaced_links_count":0},"website_defacement_report":[]}}"#
                }),
            )
            .route(
                "/api/reports/rbl/all",
                get(|| async {
                    r#"{"code":0,"message":"success","data":{"report_details":{"totalDomains":"0","totalIps":"0","blDomainCount":"0","blIpCount":"0"},"rbl_ip_report":[]}}"#
                }),
            )
            .route(
                "/api/reports/brand_reputation/all",
                get(|| async {
                    r#"{"code":0,"message":"success","data":{"report_details":{"malware_count":"0","phishing_count":"0","unwanted_software_count":"0"},"brand_reputation_report":[]}}"#
                }),
            )
            .route(
                "/api/reports/sla_reports/executive_summary/77012000000004538",
                get(|| async {
                    r#"{
                      "code": 0,
                      "message": "success",
                      "data": {
                        "summary": {"best_response_time":{"time":20.0}},
                        "sla_details": [
                          {"id":"1","name":"DNS Check","availability":{"availability":100.0},"response_time":{"response_time":20.0}}
                        ],
                        "info": {"resource_name":"joanathan.in"}
                      }
                    }"#
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });
        let auth = Arc::new(
            AuthManager::with_store(
                AppConfig::default(),
                Box::new(StaticTokenStore {
                    bundle: TokenBundle {
                        access_token: "live-tok".to_string(),
                        refresh_token: "ref".to_string(),
                        expires_at: Utc::now() + Duration::minutes(30),
                        dc: DataCenter::Com,
                        scopes: vec![],
                    },
                }),
            )
            .expect("auth"),
        );
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let svc = Site24x7Service::new(client);

        let sec = svc
            .get_security_posture(Some(30))
            .await
            .expect("security posture");
        assert_eq!(sec.total_ssl_certs, 2);
        assert_eq!(sec.expiring_soon_count, 1);
        assert_eq!(sec.weak_or_vulnerable_ssl_count, 0);
        assert_eq!(sec.overall_risk_level, "WARNING");

        let sla = svc
            .get_sla_executive_summary("77012000000004538", None)
            .await
            .expect("sla summary");
        assert_eq!(sla.items[0].response_time_ms, Some(20.0));
        assert_eq!(sla.items[0].availability_status, None);
    }

    #[tokio::test]
    async fn mcp_response_cache_and_singleflight_coalescing() {
        let alarm_hits = Arc::new(AtomicUsize::new(0));
        let alarm_hits_srv = Arc::clone(&alarm_hits);

        let app = Router::new()
            .route(
                "/api/reports/alarm",
                get(move || {
                    let c = Arc::clone(&alarm_hits_srv);
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                        (
                            StatusCode::OK,
                            r#"{"code":0,"message":"success","data":{"alarms":[]}}"#,
                        )
                    }
                }),
            )
            .route(
                "/api/{*rest}",
                get(|| async {
                    (
                        StatusCode::NOT_FOUND,
                        r#"{"code":404,"message":"not found"}"#,
                    )
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_handle = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });

        let auth = Arc::new(
            AuthManager::with_store(
                AppConfig::default(),
                Box::new(StaticTokenStore {
                    bundle: TokenBundle {
                        access_token: "tok".to_string(),
                        refresh_token: "ref".to_string(),
                        expires_at: Utc::now() + Duration::minutes(30),
                        dc: DataCenter::Com,
                        scopes: vec![],
                    },
                }),
            )
            .expect("auth"),
        );

        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client")
                .with_response_cache_ttl(Some(std::time::Duration::from_secs(30)));

        // 5 concurrent identical GET requests coalesce into 1 upstream call via singleflight
        let (r1, r2, r3, r4, r5) = tokio::join!(
            client.get::<serde_json::Value>("/reports/alarm?period=1"),
            client.get::<serde_json::Value>("/reports/alarm?period=1"),
            client.get::<serde_json::Value>("/reports/alarm?period=1"),
            client.get::<serde_json::Value>("/reports/alarm?period=1"),
            client.get::<serde_json::Value>("/reports/alarm?period=1"),
        );
        assert!(r1.is_ok() && r2.is_ok() && r3.is_ok() && r4.is_ok() && r5.is_ok());
        assert_eq!(alarm_hits.load(Ordering::SeqCst), 1);

        // Warm call reuses 30s response cache (0 additional upstream calls)
        let r6 = client
            .get::<serde_json::Value>("/reports/alarm?period=1")
            .await;
        assert!(r6.is_ok());
        assert_eq!(alarm_hits.load(Ordering::SeqCst), 1);

        // Invalidate cache -> next request hits server again
        client.invalidate_response_cache().await;
        let r7 = client
            .get::<serde_json::Value>("/reports/alarm?period=1")
            .await;
        assert!(r7.is_ok());
        assert_eq!(alarm_hits.load(Ordering::SeqCst), 2);

        server_handle.abort();
    }
}
