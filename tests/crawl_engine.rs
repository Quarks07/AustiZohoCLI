//! Integration tests for `crawler::engine` using an in-memory `FakeTransport` and real SQLite DBs.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use s247::crawler::engine::{CrawlOptions, EngineError, PageOutcome, crawl, crawl_with_sleeper};
use s247::crawler::error::CrawlError;
use s247::crawler::fetch::{FetchOptions, RawResponse, Transport, TransportError};
use s247::storage::documents::{
    DocumentStatus, StatusReason, find_document_id, get_document, links_of, status_counts,
};
use s247::storage::open;
use s247::storage::runs::{RunStatus, latest_run};
use url::Url;

type QueuedResult = Result<RawResponse, TransportError>;

#[derive(Debug, Clone)]
struct RecordedRequest {
    url: String,
    headers: Vec<(String, String)>,
}

struct FakeTransport {
    routes: Mutex<HashMap<String, VecDeque<QueuedResult>>>,
    requests: Mutex<Vec<RecordedRequest>>,
}

impl FakeTransport {
    fn new() -> Self {
        Self {
            routes: Mutex::new(HashMap::new()),
            requests: Mutex::new(Vec::new()),
        }
    }

    fn push(&self, url: &str, resp: QueuedResult) {
        self.routes
            .lock()
            .expect("lock routes")
            .entry(url.to_string())
            .or_default()
            .push_back(resp);
    }

    fn set_html(&self, url: &str, html: &str) {
        self.push(url, Ok(html_response(200, html, None, None, None)));
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().expect("lock requests").clone()
    }

    fn requested_urls(&self) -> Vec<String> {
        self.requests().into_iter().map(|r| r.url).collect()
    }
}

impl Transport for FakeTransport {
    fn get(&self, url: &Url, headers: &[(&str, String)]) -> Result<RawResponse, TransportError> {
        self.requests
            .lock()
            .expect("lock requests")
            .push(RecordedRequest {
                url: url.to_string(),
                headers: headers
                    .iter()
                    .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
                    .collect(),
            });

        let mut routes = self.routes.lock().expect("lock routes");
        if let Some(queue) = routes.get_mut(url.as_str()) {
            if queue.len() > 1 {
                return queue.pop_front().expect("non-empty queue");
            }
            if let Some(last) = queue.front() {
                return last.clone();
            }
        }
        Ok(RawResponse {
            status: 404,
            headers: Vec::new(),
            body: Vec::new(),
        })
    }
}

fn html_response(
    status: u16,
    body: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    x_robots_tag: Option<&str>,
) -> RawResponse {
    let mut headers = vec![(
        "content-type".to_string(),
        "text/html; charset=utf-8".to_string(),
    )];
    if let Some(e) = etag {
        headers.push(("etag".to_string(), e.to_string()));
    }
    if let Some(lm) = last_modified {
        headers.push(("last-modified".to_string(), lm.to_string()));
    }
    if let Some(xr) = x_robots_tag {
        headers.push(("x-robots-tag".to_string(), xr.to_string()));
    }
    RawResponse {
        status,
        headers,
        body: body.as_bytes().to_vec(),
    }
}

fn text_response(status: u16, body: &str) -> RawResponse {
    RawResponse {
        status,
        headers: vec![("content-type".to_string(), "text/plain".to_string())],
        body: body.as_bytes().to_vec(),
    }
}

fn redirect_response(status: u16, location: &str) -> RawResponse {
    RawResponse {
        status,
        headers: vec![("location".to_string(), location.to_string())],
        body: Vec::new(),
    }
}

fn article_html(
    title: &str,
    body: &str,
    links: &[&str],
    canonical: Option<&str>,
    robots_meta: Option<&str>,
) -> String {
    let canonical_tag = canonical
        .map(|c| format!(r#"<link rel="canonical" href="{c}">"#))
        .unwrap_or_default();
    let robots_tag = robots_meta
        .map(|r| format!(r#"<meta name="robots" content="{r}">"#))
        .unwrap_or_default();
    let links_html = links
        .iter()
        .map(|href| format!(r#"<a href="{href}">{href}</a>"#))
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        r#"<!DOCTYPE html>
<html>
<head>
  <title>{title} | Site24x7 Online Help</title>
  {canonical_tag}
  {robots_tag}
</head>
<body>
  <article>
    <h1>{title}</h1>
    <p>{body}</p>
    {links_html}
  </article>
</body>
</html>"#
    )
}

fn fast_opts(seeds: &[&str]) -> CrawlOptions {
    CrawlOptions {
        seeds: seeds.iter().map(|s| (*s).to_string()).collect(),
        request_delay_ms: 0,
        fetch: FetchOptions {
            force: false,
            max_retries: 3,
            backoff_base_ms: 0,
        },
        ..CrawlOptions::default()
    }
}

#[test]
fn bfs_seed_to_three_pages_respects_depth_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let transport = FakeTransport::new();

    transport.push(
        "https://www.site24x7.com/help/robots.txt",
        Ok(text_response(404, "")),
    );
    transport.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(200, "User-agent: *\nAllow: /help/\n")),
    );
    transport.set_html(
        "https://www.site24x7.com/help/",
        &article_html(
            "Help Home",
            "Welcome to help.",
            &["/help/d1-a.html", "/help/d1-b.html"],
            None,
            None,
        ),
    );
    transport.set_html(
        "https://www.site24x7.com/help/d1-a.html",
        &article_html("Depth 1 A", "Page A.", &["/help/d2.html"], None, None),
    );
    transport.set_html(
        "https://www.site24x7.com/help/d1-b.html",
        &article_html("Depth 1 B", "Page B.", &[], None, None),
    );
    transport.set_html(
        "https://www.site24x7.com/help/d2.html",
        &article_html("Depth 2", "Too deep.", &[], None, None),
    );

    let mut opts = fast_opts(&["https://www.site24x7.com/help/"]);
    opts.max_depth = 1;

    let mut events = Vec::new();
    let report = crawl(&conn, &transport, &opts, &mut |ev| events.push(ev.clone())).expect("crawl");

    assert_eq!(report.counters.visited, 3);
    assert_eq!(report.counters.new, 3);
    assert!(!report.pages_limit_reached);
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(|e| e.outcome == PageOutcome::New));

    let urls = transport.requested_urls();
    assert!(!urls.contains(&"https://www.site24x7.com/help/d2.html".to_string()));
    assert_eq!(
        find_document_id(&conn, "https://www.site24x7.com/help/d2.html").expect("find"),
        None
    );

    let run = latest_run(&conn).expect("latest").expect("run exists");
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.counters.new, 3);
}

#[test]
fn max_pages_stops_bfs_and_marks_limit_reached() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let transport = FakeTransport::new();

    transport.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(200, "User-agent: *\nAllow: /help/\n")),
    );
    transport.set_html(
        "https://www.site24x7.com/help/",
        &article_html(
            "Seed",
            "Root page.",
            &["/help/p1.html", "/help/p2.html", "/help/p3.html"],
            None,
            None,
        ),
    );
    transport.set_html(
        "https://www.site24x7.com/help/p1.html",
        &article_html("P1", "Page 1.", &[], None, None),
    );
    transport.set_html(
        "https://www.site24x7.com/help/p2.html",
        &article_html("P2", "Page 2.", &[], None, None),
    );
    transport.set_html(
        "https://www.site24x7.com/help/p3.html",
        &article_html("P3", "Page 3.", &[], None, None),
    );

    let mut opts = fast_opts(&["https://www.site24x7.com/help/"]);
    opts.max_pages = 2;

    let report = crawl(&conn, &transport, &opts, &mut |_| {}).expect("crawl");
    assert_eq!(report.counters.visited, 2);
    assert_eq!(report.counters.new, 2);
    assert!(report.pages_limit_reached);

    let counts = status_counts(&conn).expect("counts");
    assert_eq!(counts.active, 2);
}

#[test]
fn robots_disallowed_url_is_never_fetched_and_marks_existing_doc_disallowed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");

    // Run 1: secret.html is allowed and stored as ACTIVE.
    let t1 = FakeTransport::new();
    t1.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    t1.set_html(
        "https://www.site24x7.com/help/",
        &article_html("Home", "Root.", &["/help/secret.html"], None, None),
    );
    t1.set_html(
        "https://www.site24x7.com/help/secret.html",
        &article_html("Secret", "Used to be public.", &[], None, None),
    );

    let opts = fast_opts(&["https://www.site24x7.com/help/"]);
    crawl(&conn, &t1, &opts, &mut |_| {}).expect("run 1");
    let secret_id = find_document_id(&conn, "https://www.site24x7.com/help/secret.html")
        .expect("find")
        .expect("secret exists");

    // Run 2: robots.txt now disallows /help/secret.html.
    let t2 = FakeTransport::new();
    t2.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(
            200,
            "User-agent: *\nDisallow: /help/secret.html\n",
        )),
    );
    t2.set_html(
        "https://www.site24x7.com/help/",
        &article_html("Home", "Root.", &["/help/secret.html"], None, None),
    );
    t2.set_html(
        "https://www.site24x7.com/help/secret.html",
        &article_html("Secret", "Should never be fetched.", &[], None, None),
    );

    let r2 = crawl(&conn, &t2, &opts, &mut |_| {}).expect("run 2");
    assert_eq!(r2.counters.disallowed, 1);
    assert_eq!(r2.counters.visited, 1);
    assert!(
        !t2.requested_urls()
            .contains(&"https://www.site24x7.com/help/secret.html".to_string())
    );

    let detail = get_document(&conn, secret_id).expect("get").expect("doc");
    assert_eq!(detail.summary.status, DocumentStatus::Disallowed);
    assert_eq!(detail.summary.status_reason, Some(StatusReason::Robots));
}

#[test]
fn noindex_and_x_robots_tag_follow_links_unless_nofollow_and_mark_existing_disallowed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");

    // Pre-seed noindex target in run 1 so we verify status transitions to DISALLOWED (Noindex).
    let t1 = FakeTransport::new();
    t1.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    t1.set_html(
        "https://www.site24x7.com/help/meta-noindex.html",
        &article_html("Old Page", "Was indexed.", &[], None, None),
    );
    crawl(
        &conn,
        &t1,
        &fast_opts(&["https://www.site24x7.com/help/meta-noindex.html"]),
        &mut |_| {},
    )
    .expect("run 1");
    let old_id = find_document_id(&conn, "https://www.site24x7.com/help/meta-noindex.html")
        .expect("find")
        .expect("exists");

    let t2 = FakeTransport::new();
    t2.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    t2.set_html(
        "https://www.site24x7.com/help/",
        &article_html(
            "Seed",
            "Root.",
            &["/help/meta-noindex.html", "/help/header-noindex.html"],
            None,
            None,
        ),
    );
    // Meta noindex (follow allowed): marks existing doc DISALLOWED and queues child.html
    t2.set_html(
        "https://www.site24x7.com/help/meta-noindex.html",
        &article_html(
            "Meta Noindex",
            "Do not store.",
            &["/help/followed-child.html"],
            None,
            Some("noindex"),
        ),
    );
    // Header X-Robots-Tag: noindex, nofollow: not stored, and blocked-child is NOT queued
    t2.push(
        "https://www.site24x7.com/help/header-noindex.html",
        Ok(html_response(
            200,
            &article_html(
                "Header Noindex",
                "Do not store or follow.",
                &["/help/blocked-child.html"],
                None,
                None,
            ),
            None,
            None,
            Some("noindex, nofollow"),
        )),
    );
    t2.set_html(
        "https://www.site24x7.com/help/followed-child.html",
        &article_html("Followed Child", "Should be stored.", &[], None, None),
    );
    t2.set_html(
        "https://www.site24x7.com/help/blocked-child.html",
        &article_html("Blocked Child", "Must not be fetched.", &[], None, None),
    );

    let r2 = crawl(
        &conn,
        &t2,
        &fast_opts(&["https://www.site24x7.com/help/"]),
        &mut |_| {},
    )
    .expect("run 2");
    assert_eq!(r2.counters.disallowed, 2);
    assert_eq!(r2.counters.new, 2); // seed + followed-child

    let old_doc = get_document(&conn, old_id).expect("get").expect("doc");
    assert_eq!(old_doc.summary.status, DocumentStatus::Disallowed);
    assert_eq!(old_doc.summary.status_reason, Some(StatusReason::Noindex));
    assert!(
        find_document_id(&conn, "https://www.site24x7.com/help/header-noindex.html")
            .expect("find")
            .is_none()
    );
    assert!(
        find_document_id(&conn, "https://www.site24x7.com/help/followed-child.html")
            .expect("find")
            .is_some()
    );
    assert!(
        !t2.requested_urls()
            .contains(&"https://www.site24x7.com/help/blocked-child.html".to_string())
    );
}

#[test]
fn gone_404_marks_missing_while_503_after_retries_leaves_doc_active() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");

    // Run 1: store page-404 and page-503.
    let t1 = FakeTransport::new();
    t1.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    t1.set_html(
        "https://www.site24x7.com/help/",
        &article_html(
            "Seed",
            "Root.",
            &["/help/page-404.html", "/help/page-503.html"],
            None,
            None,
        ),
    );
    t1.set_html(
        "https://www.site24x7.com/help/page-404.html",
        &article_html("Page 404", "Here today.", &[], None, None),
    );
    t1.set_html(
        "https://www.site24x7.com/help/page-503.html",
        &article_html("Page 503", "Here today.", &[], None, None),
    );

    let opts = fast_opts(&["https://www.site24x7.com/help/"]);
    crawl(&conn, &t1, &opts, &mut |_| {}).expect("run 1");

    let id_404 = find_document_id(&conn, "https://www.site24x7.com/help/page-404.html")
        .expect("find")
        .expect("404 doc");
    let id_503 = find_document_id(&conn, "https://www.site24x7.com/help/page-503.html")
        .expect("find")
        .expect("503 doc");

    // Run 2: page-404 returns 404, page-503 always returns 503.
    let t2 = FakeTransport::new();
    t2.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    t2.set_html(
        "https://www.site24x7.com/help/",
        &article_html(
            "Seed",
            "Root.",
            &["/help/page-404.html", "/help/page-503.html"],
            None,
            None,
        ),
    );
    t2.push(
        "https://www.site24x7.com/help/page-404.html",
        Ok(text_response(404, "not found")),
    );
    t2.push(
        "https://www.site24x7.com/help/page-503.html",
        Ok(text_response(503, "busy")),
    );

    let r2 = crawl(&conn, &t2, &opts, &mut |_| {}).expect("run 2");
    assert_eq!(r2.counters.missing, 1);
    assert_eq!(r2.counters.failed, 1);

    let doc_404 = get_document(&conn, id_404).expect("get").expect("doc");
    assert_eq!(doc_404.summary.status, DocumentStatus::Missing);
    assert_eq!(doc_404.summary.status_reason, Some(StatusReason::Http404));

    let doc_503 = get_document(&conn, id_503).expect("get").expect("doc");
    assert_eq!(doc_503.summary.status, DocumentStatus::Active);
    assert_eq!(doc_503.summary.status_reason, None);
}

#[test]
fn second_run_with_304_parent_requeues_children() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");

    // Run 1: parent with ETag links to child.
    let t1 = FakeTransport::new();
    t1.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    t1.push(
        "https://www.site24x7.com/help/",
        Ok(html_response(
            200,
            &article_html(
                "Parent",
                "Initial parent.",
                &["/help/child.html"],
                None,
                None,
            ),
            Some("\"p-v1\""),
            Some("Mon, 07 Dec 2026 00:00:00 GMT"),
            None,
        )),
    );
    t1.push(
        "https://www.site24x7.com/help/child.html",
        Ok(html_response(
            200,
            &article_html("Child", "Child v1.", &[], None, None),
            Some("\"c-v1\""),
            None,
            None,
        )),
    );

    let opts = fast_opts(&["https://www.site24x7.com/help/"]);
    let r1 = crawl(&conn, &t1, &opts, &mut |_| {}).expect("run 1");
    assert_eq!(r1.counters.new, 2);

    let parent_id = find_document_id(&conn, "https://www.site24x7.com/help/")
        .expect("find")
        .expect("parent");
    assert_eq!(
        links_of(&conn, parent_id).expect("links"),
        vec!["https://www.site24x7.com/help/child.html"]
    );

    // Run 2: parent returns 304, child has updated body.
    let t2 = FakeTransport::new();
    t2.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    t2.push(
        "https://www.site24x7.com/help/",
        Ok(RawResponse {
            status: 304,
            headers: Vec::new(),
            body: Vec::new(),
        }),
    );
    t2.push(
        "https://www.site24x7.com/help/child.html",
        Ok(html_response(
            200,
            &article_html("Child", "Child v2 updated text.", &[], None, None),
            Some("\"c-v2\""),
            None,
            None,
        )),
    );

    let r2 = crawl(&conn, &t2, &opts, &mut |_| {}).expect("run 2");
    assert_eq!(r2.counters.not_modified, 1);
    assert_eq!(r2.counters.updated, 1);
    assert_eq!(r2.counters.visited, 2);

    let parent_req = t2
        .requests()
        .into_iter()
        .find(|r| r.url == "https://www.site24x7.com/help/")
        .expect("parent req");
    assert!(
        parent_req
            .headers
            .iter()
            .any(|(k, v)| k == "if-none-match" && v == "\"p-v1\"")
    );

    let child_id = find_document_id(&conn, "https://www.site24x7.com/help/child.html")
        .expect("find")
        .expect("child");
    let child_doc = get_document(&conn, child_id)
        .expect("get")
        .expect("child doc");
    assert!(child_doc.clean_text.contains("Child v2 updated text."));
}

#[test]
fn redirect_to_out_of_scope_host_is_never_requested() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let transport = FakeTransport::new();

    transport.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    transport.push(
        "https://www.site24x7.com/help/",
        Ok(redirect_response(
            302,
            "https://www.site24x7.eu/help/eu.html",
        )),
    );

    let report = crawl(
        &conn,
        &transport,
        &fast_opts(&["https://www.site24x7.com/help/"]),
        &mut |_| {},
    )
    .expect("crawl");

    assert_eq!(report.counters.visited, 1);
    assert_eq!(report.counters.skipped, 1);
    assert_eq!(report.counters.missing, 0);
    assert!(
        !transport
            .requested_urls()
            .iter()
            .any(|u| u.contains("site24x7.eu"))
    );
}

#[test]
fn canonical_alias_and_redirect_prevent_duplicate_document_storage() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let transport = FakeTransport::new();

    transport.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    transport.set_html(
        "https://www.site24x7.com/help/",
        &article_html(
            "Seed",
            "Root.",
            &[
                "/help/guide.html",
                "/help/guide-dup.html",
                "/help/guide-redir.html",
            ],
            None,
            None,
        ),
    );
    transport.set_html(
        "https://www.site24x7.com/help/guide.html",
        &article_html(
            "Guide",
            "Canonical guide text.",
            &[],
            Some("https://www.site24x7.com/help/guide.html"),
            None,
        ),
    );
    transport.set_html(
        "https://www.site24x7.com/help/guide-dup.html",
        &article_html(
            "Guide Duplicate",
            "Canonical guide text.",
            &[],
            Some("https://www.site24x7.com/help/guide.html"),
            None,
        ),
    );
    transport.push(
        "https://www.site24x7.com/help/guide-redir.html",
        Ok(redirect_response(301, "/help/guide.html")),
    );

    let report = crawl(
        &conn,
        &transport,
        &fast_opts(&["https://www.site24x7.com/help/"]),
        &mut |_| {},
    )
    .expect("crawl");

    assert_eq!(report.counters.new, 2); // seed + guide.html
    assert_eq!(report.counters.skipped, 2); // guide-dup + guide-redir

    let counts = status_counts(&conn).expect("counts");
    assert_eq!(counts.active, 2);

    let guide_id = find_document_id(&conn, "https://www.site24x7.com/help/guide.html")
        .expect("find")
        .expect("guide");
    assert_eq!(
        find_document_id(&conn, "https://www.site24x7.com/help/guide-dup.html").expect("alias 1"),
        Some(guide_id)
    );
    assert_eq!(
        find_document_id(&conn, "https://www.site24x7.com/help/guide-redir.html").expect("alias 2"),
        Some(guide_id)
    );
}

#[test]
fn dry_run_writes_no_documents_chunks_links_or_aliases_but_records_run() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let transport = FakeTransport::new();

    transport.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    transport.set_html(
        "https://www.site24x7.com/help/",
        &article_html("Home", "Dry run content.", &["/help/sub.html"], None, None),
    );
    transport.set_html(
        "https://www.site24x7.com/help/sub.html",
        &article_html("Sub", "Sub content.", &[], None, None),
    );

    let mut opts = fast_opts(&["https://www.site24x7.com/help/"]);
    opts.dry_run = true;

    let report = crawl(&conn, &transport, &opts, &mut |_| {}).expect("dry run");
    assert_eq!(report.counters.visited, 2);
    assert_eq!(report.counters.new, 2);

    for table in [
        "documents",
        "document_chunks",
        "document_links",
        "document_url_aliases",
    ] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .expect("count");
        assert_eq!(count, 0, "expected 0 rows in {table} during dry-run");
    }

    let run = latest_run(&conn).expect("latest").expect("run row");
    assert!(run.dry_run);
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(run.counters.new, 2);
}

#[test]
fn force_omits_conditional_headers_and_reprocesses_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");

    let t1 = FakeTransport::new();
    t1.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    t1.push(
        "https://www.site24x7.com/help/",
        Ok(html_response(
            200,
            &article_html("Home", "Same body.", &[], None, None),
            Some("\"etag-force\""),
            Some("Tue, 08 Dec 2026 00:00:00 GMT"),
            None,
        )),
    );

    crawl(
        &conn,
        &t1,
        &fast_opts(&["https://www.site24x7.com/help/"]),
        &mut |_| {},
    )
    .expect("run 1");

    let t2 = FakeTransport::new();
    t2.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    t2.push(
        "https://www.site24x7.com/help/",
        Ok(html_response(
            200,
            &article_html("Home", "Same body.", &[], None, None),
            Some("\"etag-force\""),
            Some("Tue, 08 Dec 2026 00:00:00 GMT"),
            None,
        )),
    );

    let mut force_opts = fast_opts(&["https://www.site24x7.com/help/"]);
    force_opts.force = true;

    let r2 = crawl(&conn, &t2, &force_opts, &mut |_| {}).expect("run 2");
    assert_eq!(r2.counters.unchanged, 1);

    let page_req = t2
        .requests()
        .into_iter()
        .find(|r| r.url == "https://www.site24x7.com/help/")
        .expect("req");
    assert!(
        !page_req
            .headers
            .iter()
            .any(|(k, _)| k == "if-none-match" || k == "if-modified-since")
    );
}

#[test]
fn robots_503_fails_run_closed_and_records_error_summary() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let transport = FakeTransport::new();

    transport.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(503, "service unavailable")),
    );
    transport.set_html(
        "https://www.site24x7.com/help/",
        &article_html("Home", "Must never fetch.", &[], None, None),
    );

    let err = crawl(
        &conn,
        &transport,
        &fast_opts(&["https://www.site24x7.com/help/"]),
        &mut |_| {},
    )
    .expect_err("robots 503 must fail closed");

    assert!(matches!(
        err,
        EngineError::Crawl(CrawlError::RobotsUnavailable(_))
    ));
    assert_eq!(
        transport.requested_urls(),
        vec!["https://www.site24x7.com/robots.txt"]
    );

    let run = latest_run(&conn).expect("latest").expect("run row");
    assert_eq!(run.status, RunStatus::Failed);
    let summary = run.error_summary.expect("error summary");
    assert!(summary.contains("503"), "summary={summary}");
}

#[test]
fn robots_404_allows_crawl_and_skips_non_html_and_no_main_content() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let transport = FakeTransport::new();

    transport.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    transport.set_html(
        "https://www.site24x7.com/help/",
        &article_html(
            "Home",
            "Seed.",
            &["/help/no-article", "/help/blob-page"],
            None,
            None,
        ),
    );
    transport.set_html(
        "https://www.site24x7.com/help/no-article",
        "<html><head><title>Empty</title></head><body><p>No article wrapper.</p></body></html>",
    );
    transport.push(
        "https://www.site24x7.com/help/blob-page",
        Ok(RawResponse {
            status: 200,
            headers: vec![(
                "content-type".to_string(),
                "application/octet-stream".to_string(),
            )],
            body: b"binary".to_vec(),
        }),
    );

    let report = crawl(
        &conn,
        &transport,
        &fast_opts(&["https://www.site24x7.com/help/"]),
        &mut |_| {},
    )
    .expect("robots 404 allows crawl");

    assert_eq!(report.counters.new, 1);
    assert_eq!(report.counters.skipped, 2);
}

#[test]
fn rate_limiter_skips_robots_first_request_and_honors_crawl_delay() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let transport = FakeTransport::new();

    transport.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(200, "User-agent: *\nCrawl-delay: 2\n")),
    );
    transport.set_html(
        "https://www.site24x7.com/help/",
        &article_html("Home", "Root.", &["/help/next.html"], None, None),
    );
    transport.set_html(
        "https://www.site24x7.com/help/next.html",
        &article_html("Next", "Second page.", &[], None, None),
    );

    let mut opts = fast_opts(&["https://www.site24x7.com/help/"]);
    opts.request_delay_ms = 500;

    let mut sleeps = Vec::new();
    let report = crawl_with_sleeper(&conn, &transport, &opts, &mut |_| {}, &mut |d| {
        sleeps.push(d)
    })
    .expect("crawl");

    assert_eq!(report.counters.new, 2);
    // robots.txt = 0 sleep; seed = 2s; next = 2s -> exactly 2 sleeps of 2s
    assert_eq!(sleeps, vec![Duration::from_secs(2), Duration::from_secs(2)]);
}

#[test]
fn storage_error_during_crawl_ends_run_as_failed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let transport = FakeTransport::new();
    transport.push(
        "https://www.site24x7.com/robots.txt",
        Ok(text_response(404, "")),
    );
    transport.set_html(
        "https://www.site24x7.com/help/",
        &article_html("Home", "Seed.", &[], None, None),
    );

    // Drop document_links so store_crawled_page hits a real SQLite error mid-run,
    // while crawl_runs remains intact for best-effort finish_run(Failed).
    conn.execute("DROP TABLE document_links", [])
        .expect("drop document_links");

    let err = crawl(
        &conn,
        &transport,
        &fast_opts(&["https://www.site24x7.com/help/"]),
        &mut |_| {},
    )
    .expect_err("must fail on storage error");
    assert!(matches!(err, EngineError::Storage(_)));

    let run = latest_run(&conn).expect("latest").expect("run row");
    assert_eq!(run.status, RunStatus::Failed);
    assert!(run.error_summary.is_some());
}
