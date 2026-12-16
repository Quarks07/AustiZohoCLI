#[cfg(unix)]
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
#[cfg(unix)]
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use reqwest::Method;
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
#[cfg(unix)]
use tokio::sync::Notify;

#[cfg(unix)]
use crate::api::Site24x7Client;
#[cfg(unix)]
use crate::auth::AuthManager;
#[cfg(unix)]
use crate::config::AppConfig;
use crate::config::DataCenter;
use crate::error::AppError;

pub const DEFAULT_DAEMON_IDLE_TIMEOUT_SECS: u64 = 300;
#[cfg(unix)]
const DAEMON_CACHE_TTL_SECS: u64 = 30;
#[cfg(unix)]
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
#[cfg(not(unix))]
const UNSUPPORTED_PLATFORM_MSG: &str = "s247 daemon requires Unix domain sockets (macOS/Linux); the CLI runs standalone direct HTTPS on this platform";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum DaemonRequest {
    Ping,
    Shutdown,
    ProxyGet {
        base_url: String,
        path: String,
        #[serde(default)]
        extra_headers: Vec<(String, String)>,
        #[serde(default)]
        bypass_cache: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DaemonResponse {
    Pong {
        ok: bool,
        pid: u32,
        uptime_secs: u64,
        cached_entries: usize,
        socket_path: String,
    },
    ShutdownAck {
        ok: bool,
    },
    HttpResult {
        status: u16,
        body: String,
        cache_hit: bool,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct DaemonStatusReport {
    pub running: bool,
    pub socket_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uptime_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_entries: Option<usize>,
    pub message: String,
}

/// Returns the user-private Unix domain socket path `$TMPDIR/s247-$UID.sock`.
pub fn daemon_socket_path() -> PathBuf {
    let dir = std::env::temp_dir();
    let uid = current_uid_label();
    dir.join(format!("s247-{uid}.sock"))
}

fn current_uid_label() -> String {
    if let Ok(uid) = std::env::var("UID")
        && !uid.trim().is_empty()
    {
        return uid.trim().to_string();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Some(home) = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf())
            && let Ok(meta) = fs::metadata(home)
        {
            return meta.uid().to_string();
        }
    }
    "user".to_string()
}

/// Fast client proxy check: returns `Some(Ok((status, body)))` when the local `s247 daemon` is
/// running and serves the requested `GET` over its warm HTTP/2 pool + in-memory cache, or `None`
/// cleanly in <0.2ms if the daemon is not running so CLI callers fall back seamlessly.
pub async fn try_proxy_get_async(
    base_url: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    bypass_cache: bool,
) -> Option<Result<(u16, String), AppError>> {
    let sock_path = daemon_socket_path();
    if !sock_path.exists() {
        return None;
    }

    let req = DaemonRequest::ProxyGet {
        base_url: base_url.to_string(),
        path: path.to_string(),
        extra_headers: extra_headers
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
        bypass_cache,
    };

    match send_daemon_request(&sock_path, &req, Duration::from_millis(250)).await {
        Ok(DaemonResponse::HttpResult { status, body, .. }) => Some(Ok((status, body))),
        Ok(DaemonResponse::Error { message }) => {
            tracing::debug!(error = %message, "Daemon proxy returned error; falling back to direct HTTP");
            None
        }
        Ok(_) => None,
        Err(err) => {
            tracing::debug!(error = %err, "Daemon socket unreachable; falling back to direct HTTP");
            None
        }
    }
}

#[cfg(unix)]
async fn send_daemon_request(
    sock_path: &Path,
    req: &DaemonRequest,
    connect_timeout: Duration,
) -> Result<DaemonResponse, AppError> {
    let stream = tokio::time::timeout(connect_timeout, UnixStream::connect(sock_path))
        .await
        .map_err(|_| AppError::Other(anyhow::anyhow!("Timed out connecting to s247 daemon")))??;
    let (reader, mut writer) = stream.into_split();
    let mut line = serde_json::to_vec(req)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await?;

    let mut buf_reader = BufReader::new(reader);
    let mut resp_line = String::new();
    let read_res = tokio::time::timeout(
        Duration::from_secs(35),
        buf_reader.read_line(&mut resp_line),
    )
    .await
    .map_err(|_| AppError::Other(anyhow::anyhow!("Timed out reading s247 daemon response")))??;
    if read_res == 0 {
        return Err(AppError::Other(anyhow::anyhow!(
            "s247 daemon closed connection unexpectedly"
        )));
    }
    Ok(serde_json::from_str(resp_line.trim())?)
}

#[cfg(not(unix))]
async fn send_daemon_request(
    _sock_path: &Path,
    _req: &DaemonRequest,
    _connect_timeout: Duration,
) -> Result<DaemonResponse, AppError> {
    Err(AppError::Other(anyhow::anyhow!(UNSUPPORTED_PLATFORM_MSG)))
}

/// Checks whether the local `s247 daemon` agent is alive over its Unix socket.
pub async fn check_daemon_status() -> DaemonStatusReport {
    let sock_path = daemon_socket_path();
    let path_str = sock_path.display().to_string();
    if !sock_path.exists() {
        return DaemonStatusReport {
            running: false,
            socket_path: path_str,
            pid: None,
            uptime_secs: None,
            cached_entries: None,
            message: "s247 daemon is not running (CLI runs standalone direct HTTPS).".to_string(),
        };
    }

    match send_daemon_request(&sock_path, &DaemonRequest::Ping, Duration::from_millis(250)).await {
        Ok(DaemonResponse::Pong {
            pid,
            uptime_secs,
            cached_entries,
            ..
        }) => DaemonStatusReport {
            running: true,
            socket_path: path_str,
            pid: Some(pid),
            uptime_secs: Some(uptime_secs),
            cached_entries: Some(cached_entries),
            message: format!(
                "s247 daemon is running (pid={pid}, uptime={uptime_secs}s, cached={cached_entries})."
            ),
        },
        _ => DaemonStatusReport {
            running: false,
            socket_path: path_str,
            pid: None,
            uptime_secs: None,
            cached_entries: None,
            message: "s247 daemon socket exists but is unresponsive (stale).".to_string(),
        },
    }
}

/// Starts `s247 daemon` in a detached background process and waits until the socket responds.
pub async fn start_daemon_detached(
    idle_timeout_secs: u64,
    dc_override: Option<DataCenter>,
) -> Result<DaemonStatusReport, AppError> {
    #[cfg(not(unix))]
    {
        let _ = (idle_timeout_secs, dc_override);
        return Err(AppError::Other(anyhow::anyhow!(UNSUPPORTED_PLATFORM_MSG)));
    }
    #[cfg(unix)]
    start_daemon_detached_unix(idle_timeout_secs, dc_override).await
}

#[cfg(unix)]
async fn start_daemon_detached_unix(
    idle_timeout_secs: u64,
    dc_override: Option<DataCenter>,
) -> Result<DaemonStatusReport, AppError> {
    let current = check_daemon_status().await;
    if current.running {
        return Ok(current);
    }

    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    if let Some(dc) = dc_override {
        cmd.arg("--dc").arg(dc.as_str());
    }
    cmd.args([
        "daemon",
        "start",
        "--foreground",
        "--idle-timeout",
        &idle_timeout_secs.max(10).to_string(),
    ]);
    cmd.stdin(std::process::Stdio::null());
    cmd.stdout(std::process::Stdio::null());
    cmd.stderr(std::process::Stdio::null());

    {
        use std::os::unix::process::CommandExt;
        // Detach child process session cleanly without shell wrapping or unsafe calls.
        let _ = cmd.process_group(0);
    }

    let mut child = cmd.spawn()?;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let st = check_daemon_status().await;
        if st.running {
            return Ok(st);
        }
        if let Ok(Some(exit)) = child.try_wait() {
            return Err(AppError::Other(anyhow::anyhow!(
                "s247 daemon exited prematurely with status {exit}"
            )));
        }
    }

    Err(AppError::Other(anyhow::anyhow!(
        "Timed out waiting for s247 daemon socket at {}",
        daemon_socket_path().display()
    )))
}

/// Stops a running `s247 daemon` cleanly and removes any stale socket file.
pub async fn stop_daemon() -> Result<DaemonStatusReport, AppError> {
    let sock_path = daemon_socket_path();
    let path_str = sock_path.display().to_string();
    if !sock_path.exists() {
        return Ok(DaemonStatusReport {
            running: false,
            socket_path: path_str,
            pid: None,
            uptime_secs: None,
            cached_entries: None,
            message: "s247 daemon is already stopped.".to_string(),
        });
    }

    let _ = send_daemon_request(
        &sock_path,
        &DaemonRequest::Shutdown,
        Duration::from_millis(300),
    )
    .await;

    for _ in 0..20 {
        if !sock_path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = fs::remove_file(&sock_path);

    Ok(DaemonStatusReport {
        running: false,
        socket_path: path_str,
        pid: None,
        uptime_secs: None,
        cached_entries: None,
        message: "s247 daemon stopped.".to_string(),
    })
}

/// Runs the local keep-alive Unix domain socket daemon until `Shutdown`, signal, or idle timeout.
pub async fn run_daemon_foreground(
    idle_timeout_secs: u64,
    dc_override: Option<DataCenter>,
) -> Result<(), AppError> {
    #[cfg(not(unix))]
    {
        let _ = (idle_timeout_secs, dc_override);
        return Err(AppError::Other(anyhow::anyhow!(UNSUPPORTED_PLATFORM_MSG)));
    }
    #[cfg(unix)]
    run_daemon_foreground_unix(idle_timeout_secs, dc_override).await
}

#[cfg(unix)]
async fn run_daemon_foreground_unix(
    idle_timeout_secs: u64,
    dc_override: Option<DataCenter>,
) -> Result<(), AppError> {
    let sock_path = daemon_socket_path();
    if sock_path.exists() {
        if matches!(
            send_daemon_request(&sock_path, &DaemonRequest::Ping, Duration::from_millis(200)).await,
            Ok(DaemonResponse::Pong { .. })
        ) {
            return Ok(());
        }
        let _ = fs::remove_file(&sock_path);
    }

    let listener = UnixListener::bind(&sock_path)?;
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600))?;
    }

    let config = AppConfig::load(dc_override)?;
    let auth = Arc::new(AuthManager::new(config.clone())?);
    let base_client = Site24x7Client::live(Arc::clone(&auth), config.dc.api_base_url(), false)?
        .with_response_cache_ttl(Some(Duration::from_secs(DAEMON_CACHE_TTL_SECS)))
        .with_daemon_proxy(false);
    base_client.spawn_warmup();

    let clients_by_base: Arc<tokio::sync::RwLock<HashMap<String, Site24x7Client>>> =
        Arc::new(tokio::sync::RwLock::new(HashMap::from([(
            config.dc.api_base_url().to_string(),
            base_client.clone(),
        )])));

    let idle_secs = idle_timeout_secs.max(10);
    let started_at = Instant::now();
    let last_activity_unix = Arc::new(AtomicU64::new(unix_now_secs()));
    let active_conns = Arc::new(AtomicUsize::new(0));
    let shutdown_notify = Arc::new(Notify::new());
    let mut idle_tick = tokio::time::interval(Duration::from_secs(5));

    loop {
        tokio::select! {
            accept_res = listener.accept() => {
                match accept_res {
                    Ok((stream, _)) => {
                        last_activity_unix.store(unix_now_secs(), Ordering::Relaxed);
                        let clients = Arc::clone(&clients_by_base);
                        let auth_c = Arc::clone(&auth);
                        let shutdown_c = Arc::clone(&shutdown_notify);
                        let active_c = Arc::clone(&active_conns);
                        let sock_str = sock_path.display().to_string();
                        let last_act_c = Arc::clone(&last_activity_unix);
                        tokio::spawn(async move {
                            active_c.fetch_add(1, Ordering::Relaxed);
                            let _ = handle_daemon_conn(
                                stream,
                                clients,
                                auth_c,
                                started_at,
                                &sock_str,
                                shutdown_c,
                                last_act_c,
                            ).await;
                            active_c.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "Daemon accept error");
                        break;
                    }
                }
            }
            _ = idle_tick.tick() => {
                let elapsed_idle = unix_now_secs().saturating_sub(last_activity_unix.load(Ordering::Relaxed));
                if active_conns.load(Ordering::Relaxed) == 0 && elapsed_idle >= idle_secs {
                    tracing::info!(idle_secs, "s247 daemon idle timeout reached; shutting down cleanly");
                    break;
                }
            }
            _ = shutdown_notify.notified() => {
                break;
            }
            _ = tokio::signal::ctrl_c() => {
                break;
            }
        }
    }

    let _ = fs::remove_file(&sock_path);
    Ok(())
}

#[cfg(unix)]
async fn handle_daemon_conn(
    stream: UnixStream,
    clients: Arc<tokio::sync::RwLock<HashMap<String, Site24x7Client>>>,
    auth: Arc<AuthManager>,
    started_at: Instant,
    sock_str: &str,
    shutdown_notify: Arc<Notify>,
    last_activity_unix: Arc<AtomicU64>,
) -> Result<(), AppError> {
    let (reader, mut writer) = stream.into_split();
    let mut buf_reader = BufReader::new(reader);
    let mut line = String::new();
    let n = buf_reader.read_line(&mut line).await?;
    if n == 0 || line.len() > MAX_LINE_BYTES {
        return Ok(());
    }
    last_activity_unix.store(unix_now_secs(), Ordering::Relaxed);

    let req: DaemonRequest = match serde_json::from_str(line.trim()) {
        Ok(r) => r,
        Err(err) => {
            let resp = DaemonResponse::Error {
                message: format!("Invalid daemon request: {err}"),
            };
            let mut bytes = serde_json::to_vec(&resp)?;
            bytes.push(b'\n');
            writer.write_all(&bytes).await?;
            return Ok(());
        }
    };

    let resp = match req {
        DaemonRequest::Ping => {
            let guard = clients.read().await;
            let cached_entries = match guard.values().next() {
                Some(c) => c.response_cache_len().await,
                None => 0,
            };
            DaemonResponse::Pong {
                ok: true,
                pid: std::process::id(),
                uptime_secs: started_at.elapsed().as_secs(),
                cached_entries,
                socket_path: sock_str.to_string(),
            }
        }
        DaemonRequest::Shutdown => {
            shutdown_notify.notify_one();
            DaemonResponse::ShutdownAck { ok: true }
        }
        DaemonRequest::ProxyGet {
            base_url,
            path,
            extra_headers,
            bypass_cache,
        } => {
            let key = base_url.trim_end_matches('/').to_string();
            let client = {
                let guard = clients.read().await;
                guard.get(&key).cloned()
            };
            let client = match client {
                Some(c) => c,
                None => {
                    let mut guard = clients.write().await;
                    if let Some(existing) = guard.get(&key) {
                        existing.clone()
                    } else {
                        let built = Site24x7Client::live(Arc::clone(&auth), &key, false)?
                            .with_response_cache_ttl(Some(Duration::from_secs(
                                DAEMON_CACHE_TTL_SECS,
                            )))
                            .with_daemon_proxy(false);
                        guard.insert(key, built.clone());
                        built
                    }
                }
            };

            let req_client = client.with_bypass_disk_cache(bypass_cache);
            let hdr_refs: Vec<(&str, &str)> = extra_headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            match req_client
                .execute_proxy_get(&path, &hdr_refs, bypass_cache)
                .await
            {
                Ok((status, body, cache_hit)) => DaemonResponse::HttpResult {
                    status,
                    body,
                    cache_hit,
                },
                Err(err) => DaemonResponse::Error {
                    message: err.to_string(),
                },
            }
        }
    };

    let mut out = serde_json::to_vec(&resp)?;
    out.push(b'\n');
    writer.write_all(&out).await?;
    writer.flush().await?;
    let _ = Method::GET;
    Ok(())
}

#[cfg(unix)]
fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn daemon_proxy_falls_back_cleanly_when_socket_absent_or_unresponsive() {
        let missing =
            std::env::temp_dir().join(format!("s247-nonexistent-{}.sock", std::process::id()));
        let res =
            send_daemon_request(&missing, &DaemonRequest::Ping, Duration::from_millis(50)).await;
        assert!(res.is_err());

        // Real local Unix socket round-trip test without touching user's real daemon socket
        let sock_path = std::env::temp_dir().join(format!("s247-test-{}.sock", std::process::id()));
        let _ = fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path).expect("bind test unix socket");
        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept");
            let (reader, mut writer) = stream.into_split();
            let mut buf = BufReader::new(reader);
            let mut line = String::new();
            buf.read_line(&mut line).await.expect("read");
            let resp = DaemonResponse::HttpResult {
                status: 200,
                body: r#"{"code":0,"message":"success","data":{"ok":true}}"#.to_string(),
                cache_hit: true,
            };
            let mut bytes = serde_json::to_vec(&resp).expect("serialize");
            bytes.push(b'\n');
            writer.write_all(&bytes).await.expect("write");
            writer.flush().await.expect("flush");
        });

        let req = DaemonRequest::ProxyGet {
            base_url: "https://www.site24x7.in/api".to_string(),
            path: "/current_status".to_string(),
            extra_headers: Vec::new(),
            bypass_cache: false,
        };
        let got = send_daemon_request(&sock_path, &req, Duration::from_millis(250))
            .await
            .expect("daemon response");
        match got {
            DaemonResponse::HttpResult {
                status,
                body,
                cache_hit,
            } => {
                assert_eq!(status, 200);
                assert!(cache_hit);
                assert!(body.contains("success"));
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let _ = server_task.await;
        let _ = fs::remove_file(&sock_path);
    }
}
