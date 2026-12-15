use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Html;
use axum::routing::get;
use chrono::{Duration as ChronoDuration, Utc};
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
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

#[derive(Debug, Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
    location: Option<String>,
    #[serde(rename = "accounts-server")]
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

    let router = Router::new()
        .route(&callback_path, get(handle_oauth_callback))
        .with_state(shared_state);

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let server_handle = tokio::spawn(async move {
        let server = axum::serve(listener, router).with_graceful_shutdown(async {
            let _ = shutdown_rx.await;
        });
        if let Err(err) = server.await {
            tracing::warn!(error = %err, "OAuth callback server exited with error");
        }
    });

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

async fn handle_oauth_callback(
    State(state): State<CallbackServerState>,
    Query(query): Query<CallbackQuery>,
) -> (StatusCode, Html<String>) {
    let outcome = validate_callback_query(&state.expected_state, query);

    let response = match &outcome {
        Ok(_) => (
            StatusCode::OK,
            Html(render_callback_html(
                true,
                "Authentication Complete",
                "s247 is now authorized with Site24x7. You may close this browser tab and return to your terminal.",
            )),
        ),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Html(render_callback_html(
                false,
                "Authentication Failed",
                &err.to_string(),
            )),
        ),
    };

    if let Ok(mut guard) = state.tx.lock()
        && let Some(sender) = guard.take()
    {
        let _ = sender.send(outcome);
    }

    response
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
}
