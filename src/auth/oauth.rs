use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, oneshot};
use url::Url;

use crate::auth::store::TokenBundle;
use crate::config::{AppConfig, DataCenter};
use crate::error::AppError;

pub const OAUTH_CALLBACK_TIMEOUT_SECS: u64 = 180;
const DEFAULT_EXPIRES_IN_SECS: i64 = 3600;

/// Payload returned by Zoho on the local loopback OAuth callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackPayload {
    pub code: String,
    pub location: Option<String>,
    pub accounts_server: Option<String>,
}

#[derive(Debug, Default)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
    location: Option<String>,
    accounts_server: Option<String>,
}

type CallbackSender = Arc<Mutex<Option<oneshot::Sender<Result<CallbackPayload, AppError>>>>>;

#[derive(Clone)]
struct CallbackServerState {
    expected_state: String,
    tx: CallbackSender,
}

/// Raw JSON response returned by Zoho `/oauth/v2/token`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ZohoTokenResponse {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_in: Option<i64>,
    pub api_domain: Option<String>,
    pub token_type: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

/// Generates a random 128-bit hex CSRF state token using OS-seeded `RandomState`.
pub fn generate_csrf_state() -> String {
    let part1 = RandomState::new().hash_one(0x7332_3437_5f31u64);
    let part2 = RandomState::new().hash_one(0x7332_3437_5f32u64);
    format!("{part1:016x}{part2:016x}")
}

/// Builds the Zoho OAuth 2.0 authorization URL with all required parameters.
pub fn build_authorization_url(config: &AppConfig, state: &str) -> Result<Url, AppError> {
    let (client_id, _) = config.require_client_credentials()?;
    let base = format!("{}/oauth/v2/auth", config.dc.accounts_base_url());
    let mut url = Url::parse(&base)?;

    let scope = config.scopes.join(",");
    url.query_pairs_mut()
        .append_pair("scope", &scope)
        .append_pair("client_id", client_id)
        .append_pair("response_type", "code")
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("redirect_uri", &config.redirect_uri)
        .append_pair("state", state);

    Ok(url)
}

/// Parses Zoho's token endpoint response body, treating HTTP 200 payloads that contain
/// `{"error": ...}` as structured OAuth failures.
pub fn parse_zoho_token_response(body: &str) -> Result<ZohoTokenResponse, AppError> {
    let parsed: ZohoTokenResponse = serde_json::from_str(body).map_err(|e| {
        AppError::OAuthExchange(format!("Invalid JSON from Zoho token endpoint: {e}"))
    })?;

    if let Some(ref err) = parsed.error {
        let detail = parsed
            .error_description
            .as_deref()
            .map(|d| format!("{err}: {d}"))
            .unwrap_or_else(|| err.clone());
        return Err(AppError::OAuthExchange(detail));
    }

    if parsed
        .access_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none()
    {
        return Err(AppError::OAuthExchange(
            "Zoho token response omitted access_token".to_string(),
        ));
    }

    Ok(parsed)
}

/// Executes the interactive browser OAuth Authorization Code flow via a temporary local server.
pub async fn run_browser_oauth_flow(
    client: &reqwest::Client,
    config: &AppConfig,
    no_browser: bool,
) -> Result<TokenBundle, AppError> {
    config.require_client_credentials()?;

    let redirect_url = Url::parse(&config.redirect_uri)?;
    let host = redirect_url.host_str().unwrap_or("127.0.0.1").to_string();
    let port = redirect_url.port_or_known_default().ok_or_else(|| {
        AppError::Config(format!(
            "Redirect URI '{}' must include a valid port",
            config.redirect_uri
        ))
    })?;
    let callback_path = {
        let p = redirect_url.path();
        if p.is_empty() { "/" } else { p }
    }
    .to_string();

    let state = generate_csrf_state();
    let auth_url = build_authorization_url(config, &state)?;

    let listener = TcpListener::bind((host.as_str(), port))
        .await
        .map_err(|e| {
            AppError::Config(format!(
                "Failed to bind local OAuth callback listener on {host}:{port}: {e}"
            ))
        })?;

    let (tx, rx) = oneshot::channel();
    let shared_state = CallbackServerState {
        expected_state: state,
        tx: Arc::new(Mutex::new(Some(tx))),
    };

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let server_handle = spawn_callback_server(listener, callback_path, shared_state, shutdown_rx);

    eprintln!("\nOpen this URL in your browser to authorize s247:\n  {auth_url}\n");
    if !no_browser {
        if let Err(err) = open::that(auth_url.as_str()) {
            tracing::warn!(error = %err, "Could not launch system browser automatically");
            eprintln!(
                "Could not open browser automatically ({err}). Please open the URL above manually."
            );
        } else {
            eprintln!(
                "Waiting for Zoho OAuth callback on {} ...",
                config.redirect_uri
            );
        }
    } else {
        eprintln!(
            "Browser auto-open disabled (--no-browser). Waiting for callback on {} ...",
            config.redirect_uri
        );
    }

    let callback_res =
        tokio::time::timeout(Duration::from_secs(OAUTH_CALLBACK_TIMEOUT_SECS), rx).await;

    let _ = shutdown_tx.send(());
    let _ = server_handle.await;

    let payload = match callback_res {
        Ok(Ok(inner)) => inner?,
        Ok(Err(_)) => {
            return Err(AppError::OAuthExchange(
                "OAuth callback channel closed unexpectedly".to_string(),
            ));
        }
        Err(_) => return Err(AppError::OAuthTimeout(OAUTH_CALLBACK_TIMEOUT_SECS)),
    };

    exchange_code_for_tokens(client, config, &payload).await
}

/// Exchanges an authorization code for access and refresh tokens.
pub async fn exchange_code_for_tokens(
    client: &reqwest::Client,
    config: &AppConfig,
    payload: &CallbackPayload,
) -> Result<TokenBundle, AppError> {
    let detected_dc = payload
        .accounts_server
        .as_deref()
        .and_then(DataCenter::from_accounts_server)
        .or_else(|| {
            payload
                .location
                .as_deref()
                .and_then(DataCenter::from_location)
        });

    let effective_dc = detected_dc.unwrap_or(config.dc);
    if effective_dc != config.dc {
        tracing::info!(
            configured_dc = %config.dc,
            detected_dc = %effective_dc,
            "Using Zoho DC detected from OAuth callback"
        );
    }

    let token_url = format!("{}/oauth/v2/token", effective_dc.accounts_base_url());
    exchange_code_at_url(client, &token_url, effective_dc, config, &payload.code).await
}

/// Performs the authorization_code exchange against an explicit token endpoint URL.
pub async fn exchange_code_at_url(
    client: &reqwest::Client,
    token_url: &str,
    effective_dc: DataCenter,
    config: &AppConfig,
    code: &str,
) -> Result<TokenBundle, AppError> {
    let (client_id, client_secret) = config.require_client_credentials()?;

    let params = [
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("redirect_uri", config.redirect_uri.as_str()),
        ("code", code),
    ];

    let response = client.post(token_url).form(&params).send().await?;
    let status = response.status();
    let body = response.text().await?;

    if !status.is_success() {
        return Err(AppError::OAuthExchange(format!(
            "HTTP {status} from Zoho token endpoint: {body}"
        )));
    }

    let parsed = parse_zoho_token_response(&body)?;
    let access_token = parsed.access_token.ok_or_else(|| {
        AppError::OAuthExchange("Missing access_token in Zoho response".to_string())
    })?;
    let refresh_token = parsed
        .refresh_token
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::OAuthExchange(
                "Zoho did not return a refresh_token. Ensure prompt=consent and access_type=offline, \
                 or revoke previous tokens in Zoho API Console if the 20-token limit was reached."
                    .to_string(),
            )
        })?;

    let expires_in = parsed.expires_in.unwrap_or(DEFAULT_EXPIRES_IN_SECS);
    let expires_at = Utc::now() + ChronoDuration::seconds(expires_in);

    Ok(TokenBundle {
        access_token,
        refresh_token,
        expires_at,
        dc: effective_dc,
        scopes: config.scopes.clone(),
    })
}

/// Refreshes the access token using the stored refresh token, preserving the refresh token.
pub async fn refresh_access_token(
    client: &reqwest::Client,
    config: &AppConfig,
    existing: &TokenBundle,
) -> Result<TokenBundle, AppError> {
    if existing.refresh_token.trim().is_empty() {
        return Err(AppError::MissingRefreshToken);
    }

    let (client_id, client_secret) = config.require_client_credentials()?;
    let token_url = format!("{}/oauth/v2/token", existing.dc.accounts_base_url());

    refresh_access_token_at_url(client, &token_url, client_id, client_secret, existing).await
}

/// Performs the refresh_token exchange against an explicit token endpoint URL.
pub async fn refresh_access_token_at_url(
    client: &reqwest::Client,
    token_url: &str,
    client_id: &str,
    client_secret: &str,
    existing: &TokenBundle,
) -> Result<TokenBundle, AppError> {
    let params = [
        ("grant_type", "refresh_token"),
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("refresh_token", existing.refresh_token.as_str()),
    ];

    let response = client.post(token_url).form(&params).send().await?;
    let status = response.status();
    let body = response.text().await?;

    if !status.is_success() {
        return Err(AppError::OAuthExchange(format!(
            "HTTP {status} from Zoho refresh endpoint: {body}"
        )));
    }

    let parsed = parse_zoho_token_response(&body)?;
    let access_token = parsed.access_token.ok_or_else(|| {
        AppError::OAuthExchange("Missing access_token in Zoho refresh response".to_string())
    })?;

    let expires_in = parsed.expires_in.unwrap_or(DEFAULT_EXPIRES_IN_SECS);
    let expires_at = Utc::now() + ChronoDuration::seconds(expires_in);

    // Zoho does not issue a new refresh token on refresh calls; preserve the existing one.
    let refresh_token = parsed
        .refresh_token
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| existing.refresh_token.clone());

    Ok(TokenBundle {
        access_token,
        refresh_token,
        expires_at,
        dc: existing.dc,
        scopes: existing.scopes.clone(),
    })
}

const MAX_CALLBACK_REQUEST_BYTES: usize = 16 * 1024;
const CALLBACK_CONN_IO_TIMEOUT: Duration = Duration::from_secs(5);

fn spawn_callback_server(
    listener: TcpListener,
    callback_path: String,
    state: CallbackServerState,
    mut shutdown_rx: oneshot::Receiver<()>,
) -> tokio::task::JoinHandle<()> {
    let callback_path = Arc::new(callback_path);
    let shutdown = Arc::new(Notify::new());

    tokio::spawn(async move {
        let mut conns = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    shutdown.notify_waiters();
                    break;
                }
                accept_res = listener.accept() => {
                    match accept_res {
                        Ok((stream, _)) => {
                            let path = Arc::clone(&callback_path);
                            let st = state.clone();
                            let sd = Arc::clone(&shutdown);
                            conns.spawn(async move {
                                handle_callback_connection(stream, &path, st, sd).await;
                            });
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "OAuth callback accept error");
                            shutdown.notify_waiters();
                            break;
                        }
                    }
                }
                Some(_) = conns.join_next(), if !conns.is_empty() => {}
            }
        }
        while conns.join_next().await.is_some() {}
    })
}

async fn handle_callback_connection(
    mut stream: TcpStream,
    callback_path: &str,
    state: CallbackServerState,
    shutdown: Arc<Notify>,
) {
    let req_bytes = match read_http_head(&mut stream, &shutdown).await {
        Some(bytes) => bytes,
        None => return,
    };

    let Some(first_line_end) = req_bytes.windows(2).position(|w| w == b"\r\n") else {
        let _ = write_empty_response(&mut stream, "HTTP/1.1 400 Bad Request", &[]).await;
        return;
    };
    let Ok(request_line) = std::str::from_utf8(&req_bytes[..first_line_end]) else {
        let _ = write_empty_response(&mut stream, "HTTP/1.1 400 Bad Request", &[]).await;
        return;
    };

    let mut parts = request_line.split_ascii_whitespace();
    let (Some(method), Some(target), Some(_version)) = (parts.next(), parts.next(), parts.next())
    else {
        let _ = write_empty_response(&mut stream, "HTTP/1.1 400 Bad Request", &[]).await;
        return;
    };
    if parts.next().is_some() {
        let _ = write_empty_response(&mut stream, "HTTP/1.1 400 Bad Request", &[]).await;
        return;
    }

    let (path, raw_query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };

    if path != callback_path {
        let _ = write_empty_response(&mut stream, "HTTP/1.1 404 Not Found", &[]).await;
        return;
    }

    let is_head = match method {
        "GET" => false,
        "HEAD" => true,
        _ => {
            let _ = write_empty_response(
                &mut stream,
                "HTTP/1.1 405 Method Not Allowed",
                &[("allow", "GET,HEAD")],
            )
            .await;
            return;
        }
    };

    let query = parse_callback_query(raw_query);
    let outcome = validate_callback_query(&state.expected_state, query);

    let (status_line, body) = match &outcome {
        Ok(_) => (
            "HTTP/1.1 200 OK",
            render_callback_html(
                true,
                "Authentication Complete",
                "s247 is now authorized with Site24x7. You may close this browser tab and return to your terminal.",
            ),
        ),
        Err(err) => (
            "HTTP/1.1 400 Bad Request",
            render_callback_html(false, "Authentication Failed", &err.to_string()),
        ),
    };

    let _ = write_html_response(&mut stream, status_line, &body, is_head).await;

    if let Ok(mut guard) = state.tx.lock()
        && let Some(sender) = guard.take()
    {
        let _ = sender.send(outcome);
    }
}

async fn read_http_head(stream: &mut TcpStream, shutdown: &Notify) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let deadline = tokio::time::Instant::now() + CALLBACK_CONN_IO_TIMEOUT;

    loop {
        tokio::select! {
            _ = shutdown.notified() => return None,
            _ = tokio::time::sleep_until(deadline) => return None,
            res = stream.read(&mut chunk) => {
                match res {
                    Ok(0) => return None,
                    Ok(n) => {
                        if buf.len() + n > MAX_CALLBACK_REQUEST_BYTES {
                            return None;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            buf.truncate(pos + 2);
                            return Some(buf);
                        }
                    }
                    Err(_) => return None,
                }
            }
        }
    }
}

async fn write_empty_response(
    stream: &mut TcpStream,
    status_line: &str,
    extra_headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let mut head = String::with_capacity(128);
    head.push_str(status_line);
    head.push_str("\r\n");
    for (k, v) in extra_headers {
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    head.push_str("connection: close\r\ncontent-length: 0\r\n\r\n");
    tokio::time::timeout(CALLBACK_CONN_IO_TIMEOUT, async {
        stream.write_all(head.as_bytes()).await?;
        stream.flush().await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "callback write timeout"))?
}

async fn write_html_response(
    stream: &mut TcpStream,
    status_line: &str,
    body: &str,
    is_head: bool,
) -> std::io::Result<()> {
    let header = format!(
        "{status_line}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    tokio::time::timeout(CALLBACK_CONN_IO_TIMEOUT, async {
        stream.write_all(header.as_bytes()).await?;
        if !is_head {
            stream.write_all(body.as_bytes()).await?;
        }
        stream.flush().await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "callback write timeout"))?
}

fn parse_callback_query(raw_query: &str) -> CallbackQuery {
    let mut query = CallbackQuery::default();
    if raw_query.is_empty() {
        return query;
    }
    for (k, v) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        match k.as_ref() {
            "code" => query.code = Some(v.into_owned()),
            "state" => query.state = Some(v.into_owned()),
            "error" => query.error = Some(v.into_owned()),
            "error_description" => query.error_description = Some(v.into_owned()),
            "location" => query.location = Some(v.into_owned()),
            "accounts-server" => query.accounts_server = Some(v.into_owned()),
            _ => {}
        }
    }
    query
}

fn validate_callback_query(
    expected_state: &str,
    query: CallbackQuery,
) -> Result<CallbackPayload, AppError> {
    let returned_state = query.state.as_deref().unwrap_or("");
    if returned_state != expected_state {
        return Err(AppError::OAuthStateMismatch);
    }

    if let Some(error) = query.error {
        let description = query
            .error_description
            .unwrap_or_else(|| "Authorization was denied or failed".to_string());
        return Err(AppError::OAuthRejected { error, description });
    }

    let code = query
        .code
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .ok_or_else(|| {
            AppError::OAuthExchange("Missing 'code' query parameter in OAuth callback".to_string())
        })?;

    Ok(CallbackPayload {
        code,
        location: query.location,
        accounts_server: query.accounts_server,
    })
}

fn render_callback_html(success: bool, title: &str, message: &str) -> String {
    let accent = if success { "#16a34a" } else { "#dc2626" };
    let badge = if success { "SUCCESS" } else { "ERROR" };
    let escaped_title = escape_html(title);
    let escaped_message = escape_html(message);

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>s247 — {escaped_title}</title>
  <style>
    body {{
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
      background: #0f172a;
      color: #e2e8f0;
      display: flex;
      align-items: center;
      justify-content: center;
      min-height: 100vh;
      margin: 0;
      padding: 24px;
    }}
    .card {{
      max-width: 480px;
      width: 100%;
      background: #1e293b;
      border: 1px solid #334155;
      border-radius: 12px;
      padding: 28px;
      box-shadow: 0 20px 45px rgba(0, 0, 0, 0.35);
    }}
    .badge {{
      display: inline-block;
      font-size: 12px;
      font-weight: 700;
      letter-spacing: 0.08em;
      padding: 4px 10px;
      border-radius: 999px;
      background: {accent};
      color: #ffffff;
      margin-bottom: 14px;
    }}
    h1 {{
      margin: 0 0 10px;
      font-size: 22px;
      color: #f8fafc;
    }}
    p {{
      margin: 0;
      line-height: 1.55;
      color: #cbd5e1;
      word-break: break-word;
    }}
  </style>
</head>
<body>
  <main class="card">
    <div class="badge">{badge}</div>
    <h1>{escaped_title}</h1>
    <p>{escaped_message}</p>
  </main>
</body>
</html>"#
    )
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn authorization_url_contains_required_zoho_params() {
        let config = AppConfig {
            client_id: Some("1000.MYCLIENTID".to_string()),
            client_secret: Some("my-secret".to_string()),
            dc: DataCenter::Eu,
            ..Default::default()
        };

        let url = build_authorization_url(&config, "csrf-state-xyz").expect("build auth url");
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.host_str(), Some("accounts.zoho.eu"));
        assert_eq!(url.path(), "/oauth/v2/auth");

        let params: HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(
            params.get("scope").map(String::as_str),
            Some("Site24x7.Admin.Read,Site24x7.Reports.Read,Site24x7.Operations.Read")
        );
        assert_eq!(
            params.get("client_id").map(String::as_str),
            Some("1000.MYCLIENTID")
        );
        assert_eq!(
            params.get("response_type").map(String::as_str),
            Some("code")
        );
        assert_eq!(
            params.get("access_type").map(String::as_str),
            Some("offline")
        );
        assert_eq!(params.get("prompt").map(String::as_str), Some("consent"));
        assert_eq!(
            params.get("redirect_uri").map(String::as_str),
            Some("http://127.0.0.1:8787/callback")
        );
        assert_eq!(
            params.get("state").map(String::as_str),
            Some("csrf-state-xyz")
        );
    }

    #[test]
    fn parse_zoho_error_in_200_body() {
        let err_json = r#"{"error":"invalid_code"}"#;
        let err = parse_zoho_token_response(err_json).expect_err("must reject error JSON");
        assert!(matches!(err, AppError::OAuthExchange(_)));
        assert!(err.to_string().contains("invalid_code"));

        let err_desc_json =
            r#"{"error":"invalid_client","error_description":"Client secret mismatch"}"#;
        let err2 = parse_zoho_token_response(err_desc_json).expect_err("must reject error JSON");
        assert!(err2.to_string().contains("invalid_client"));
        assert!(err2.to_string().contains("Client secret mismatch"));

        let ok_json = r#"{
            "access_token": "1000.abc",
            "refresh_token": "1000.ref",
            "expires_in": 3600,
            "token_type": "Bearer"
        }"#;
        let parsed = parse_zoho_token_response(ok_json).expect("must parse valid token JSON");
        assert_eq!(parsed.access_token.as_deref(), Some("1000.abc"));
        assert_eq!(parsed.refresh_token.as_deref(), Some("1000.ref"));
        assert_eq!(parsed.expires_in, Some(3600));
    }

    #[test]
    fn callback_query_validates_csrf_state() {
        let mismatch = CallbackQuery {
            code: Some("auth-code".to_string()),
            state: Some("wrong-state".to_string()),
            error: None,
            error_description: None,
            location: None,
            accounts_server: None,
        };
        let err = validate_callback_query("expected-state", mismatch)
            .expect_err("mismatched state must fail");
        assert!(matches!(err, AppError::OAuthStateMismatch));

        let ok = CallbackQuery {
            code: Some("auth-code".to_string()),
            state: Some("expected-state".to_string()),
            error: None,
            error_description: None,
            location: Some("eu".to_string()),
            accounts_server: Some("https://accounts.zoho.eu".to_string()),
        };
        let payload = validate_callback_query("expected-state", ok).expect("valid callback");
        assert_eq!(payload.code, "auth-code");
        assert_eq!(payload.location.as_deref(), Some("eu"));
        assert_eq!(
            payload.accounts_server.as_deref(),
            Some("https://accounts.zoho.eu")
        );
    }

    fn parse_http_response(raw: &str) -> (&str, HashMap<String, String>, &str) {
        let (head, body) = raw.split_once("\r\n\r\n").expect("header/body separator");
        let mut lines = head.split("\r\n");
        let status = lines.next().expect("status line");
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        (status, headers, body)
    }

    async fn send_raw_request(addr: std::net::SocketAddr, method: &str, target: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpStream;

        let mut stream = TcpStream::connect(addr).await.expect("connect");
        let req =
            format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).await.expect("write");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.expect("read");
        String::from_utf8(raw).expect("utf8")
    }

    fn expected_callback_html(success: bool, title: &str, message: &str) -> String {
        let (accent, badge) = if success {
            ("#16a34a", "SUCCESS")
        } else {
            ("#dc2626", "ERROR")
        };
        format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\" />\n  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n  <title>s247 — {title}</title>\n  <style>\n    body {{\n      font-family: -apple-system, BlinkMacSystemFont, \"Segoe UI\", Roboto, sans-serif;\n      background: #0f172a;\n      color: #e2e8f0;\n      display: flex;\n      align-items: center;\n      justify-content: center;\n      min-height: 100vh;\n      margin: 0;\n      padding: 24px;\n    }}\n    .card {{\n      max-width: 480px;\n      width: 100%;\n      background: #1e293b;\n      border: 1px solid #334155;\n      border-radius: 12px;\n      padding: 28px;\n      box-shadow: 0 20px 45px rgba(0, 0, 0, 0.35);\n    }}\n    .badge {{\n      display: inline-block;\n      font-size: 12px;\n      font-weight: 700;\n      letter-spacing: 0.08em;\n      padding: 4px 10px;\n      border-radius: 999px;\n      background: {accent};\n      color: #ffffff;\n      margin-bottom: 14px;\n    }}\n    h1 {{\n      margin: 0 0 10px;\n      font-size: 22px;\n      color: #f8fafc;\n    }}\n    p {{\n      margin: 0;\n      line-height: 1.55;\n      color: #cbd5e1;\n      word-break: break-word;\n    }}\n  </style>\n</head>\n<body>\n  <main class=\"card\">\n    <div class=\"badge\">{badge}</div>\n    <h1>{title}</h1>\n    <p>{message}</p>\n  </main>\n</body>\n</html>"
        )
    }

    #[tokio::test]
    async fn callback_server_matches_recorded_axum_bytes() {
        // Expected values recorded verbatim from axum 0.8.9 before removal.
        let ok_body = expected_callback_html(
            true,
            "Authentication Complete",
            "s247 is now authorized with Site24x7. You may close this browser tab and return to your terminal.",
        );
        let denied_body = expected_callback_html(
            false,
            "Authentication Failed",
            "OAuth authorization rejected (access_denied): Authorization was denied or failed",
        );
        let missing_code_body = expected_callback_html(
            false,
            "Authentication Failed",
            "Zoho OAuth token exchange failed: Missing &#39;code&#39; query parameter in OAuth callback",
        );
        let mismatch_body = expected_callback_html(
            false,
            "Authentication Failed",
            "OAuth state parameter mismatch; possible CSRF attempt or stale callback.",
        );
        assert_eq!(ok_body.len(), 1416);
        assert_eq!(denied_body.len(), 1393);
        assert_eq!(missing_code_body.len(), 1403);
        assert_eq!(mismatch_body.len(), 1385);

        struct CallbackCase<'a> {
            label: &'a str,
            method: &'a str,
            target: &'a str,
            exp_status: &'a str,
            exp_ct: Option<&'a str>,
            exp_allow: Option<&'a str>,
            exp_body: &'a str,
            should_signal: bool,
        }

        let cases = [
            CallbackCase {
                label: "success",
                method: "GET",
                target: "/callback?code=abc123&state=expected-state",
                exp_status: "HTTP/1.1 200 OK",
                exp_ct: Some("text/html; charset=utf-8"),
                exp_allow: None,
                exp_body: &ok_body,
                should_signal: true,
            },
            CallbackCase {
                label: "error_access_denied",
                method: "GET",
                target: "/callback?error=access_denied&state=expected-state",
                exp_status: "HTTP/1.1 400 Bad Request",
                exp_ct: Some("text/html; charset=utf-8"),
                exp_allow: None,
                exp_body: &denied_body,
                should_signal: true,
            },
            CallbackCase {
                label: "missing_code",
                method: "GET",
                target: "/callback?state=expected-state",
                exp_status: "HTTP/1.1 400 Bad Request",
                exp_ct: Some("text/html; charset=utf-8"),
                exp_allow: None,
                exp_body: &missing_code_body,
                should_signal: true,
            },
            CallbackCase {
                label: "state_mismatch",
                method: "GET",
                target: "/callback?code=abc123&state=wrong-state",
                exp_status: "HTTP/1.1 400 Bad Request",
                exp_ct: Some("text/html; charset=utf-8"),
                exp_allow: None,
                exp_body: &mismatch_body,
                should_signal: true,
            },
            CallbackCase {
                label: "wrong_path",
                method: "GET",
                target: "/wrong?code=abc123&state=expected-state",
                exp_status: "HTTP/1.1 404 Not Found",
                exp_ct: None,
                exp_allow: None,
                exp_body: "",
                should_signal: false,
            },
            CallbackCase {
                label: "non_get_post",
                method: "POST",
                target: "/callback?code=abc123&state=expected-state",
                exp_status: "HTTP/1.1 405 Method Not Allowed",
                exp_ct: None,
                exp_allow: Some("GET,HEAD"),
                exp_body: "",
                should_signal: false,
            },
            CallbackCase {
                label: "head_callback",
                method: "HEAD",
                target: "/callback?code=abc123&state=expected-state",
                exp_status: "HTTP/1.1 200 OK",
                exp_ct: Some("text/html; charset=utf-8"),
                exp_allow: None,
                exp_body: "",
                should_signal: true,
            },
        ];

        for CallbackCase {
            label,
            method,
            target,
            exp_status,
            exp_ct,
            exp_allow,
            exp_body,
            should_signal,
        } in cases
        {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            let (tx, mut rx) = oneshot::channel();
            let state = CallbackServerState {
                expected_state: "expected-state".to_string(),
                tx: Arc::new(Mutex::new(Some(tx))),
            };
            let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
            let handle =
                spawn_callback_server(listener, "/callback".to_string(), state, shutdown_rx);

            let raw = send_raw_request(addr, method, target).await;
            let (status, headers, body) = parse_http_response(&raw);
            assert_eq!(status, exp_status, "{label}: status mismatch");
            assert_eq!(
                headers.get("content-type").map(String::as_str),
                exp_ct,
                "{label}: content-type mismatch"
            );
            assert_eq!(
                headers.get("allow").map(String::as_str),
                exp_allow,
                "{label}: allow mismatch"
            );
            assert_eq!(
                headers.get("connection").map(String::as_str),
                Some("close"),
                "{label}: connection mismatch"
            );
            assert_eq!(body, exp_body, "{label}: body mismatch");
            if label == "head_callback" {
                assert_eq!(
                    headers.get("content-length").map(String::as_str),
                    Some("1416")
                );
            } else {
                assert_eq!(
                    headers.get("content-length").map(String::as_str),
                    Some(exp_body.len().to_string()).as_deref()
                );
            }

            if should_signal {
                assert!(rx.try_recv().is_ok(), "{label}: expected callback outcome");
            } else {
                assert!(
                    matches!(rx.try_recv(), Err(oneshot::error::TryRecvError::Empty)),
                    "{label}: must not consume callback channel"
                );
            }

            let _ = shutdown_tx.send(());
            handle.await.expect("graceful shutdown completes");
        }
    }

    #[tokio::test]
    async fn callback_server_ignores_non_callback_and_decodes_query_and_shuts_down_with_idle_conn()
    {
        use tokio::net::TcpStream;

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (tx, rx) = oneshot::channel();
        let state = CallbackServerState {
            expected_state: "expected-state".to_string(),
            tx: Arc::new(Mutex::new(Some(tx))),
        };
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let handle = spawn_callback_server(listener, "/callback".to_string(), state, shutdown_rx);

        // Open an idle speculative browser connection; must not block callback or shutdown.
        let _idle = TcpStream::connect(addr).await.expect("idle connect");
        assert_eq!(
            parse_http_response(&send_raw_request(addr, "GET", "/favicon.ico").await).0,
            "HTTP/1.1 404 Not Found"
        );
        assert_eq!(
            parse_http_response(&send_raw_request(addr, "POST", "/callback").await).0,
            "HTTP/1.1 405 Method Not Allowed"
        );
        let raw = send_raw_request(
            addr,
            "GET",
            "/callback?code=auth%2B123&state=expected-state&location=eu&accounts-server=https%3A%2F%2Faccounts.zoho.eu",
        )
        .await;
        assert_eq!(parse_http_response(&raw).0, "HTTP/1.1 200 OK");
        let payload = rx.await.expect("rx").expect("valid payload");
        assert_eq!(payload.code, "auth+123");
        assert_eq!(payload.location.as_deref(), Some("eu"));
        assert_eq!(
            payload.accounts_server.as_deref(),
            Some("https://accounts.zoho.eu")
        );

        let _ = shutdown_tx.send(());
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("idle socket must exit on shutdown")
            .expect("server join");
    }

    #[tokio::test]
    async fn callback_server_timeout_keeps_listener_clean() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let (tx, rx) = oneshot::channel();
        let state = CallbackServerState {
            expected_state: "expected-state".to_string(),
            tx: Arc::new(Mutex::new(Some(tx))),
        };
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let handle = spawn_callback_server(listener, "/callback".to_string(), state, shutdown_rx);

        let res = tokio::time::timeout(Duration::from_millis(40), rx).await;
        assert!(res.is_err());

        let _ = shutdown_tx.send(());
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("shutdown after timeout")
            .expect("server join");
    }
}
