use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Deserialize;
use tempfile::NamedTempFile;
use thiserror::Error;

use crate::env::EnvSnapshot;
use crate::ollama::chat::{ChatRequest, Role};

use super::{InferenceBackend, LlmOutcome};

/// Maximum stderr bytes retained from a `claude` subprocess (64 KiB).
const MAX_STDERR_BYTES: usize = 64 * 1024;

/// Maximum stdout bytes accepted from a `claude` stream (16 MiB).
const MAX_STDOUT_BYTES: usize = 16 * 1024 * 1024;

/// Configuration for invoking the local `claude` CLI in print mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeCliConfig {
    pub command: String,
    pub model: String,
    pub timeout: Duration,
}

/// Errors produced while resolving or invoking the `claude` CLI subprocess.
#[derive(Debug, Error)]
pub enum ClaudeError {
    #[error("Claude CLI executable `{command}` was not found on PATH")]
    NotFound { command: String },

    #[error("Claude CLI timed out after {timeout_secs}s")]
    Timeout { timeout_secs: u64 },

    #[error("Claude CLI failed: {detail}")]
    ProcessFailed { detail: String },

    #[error("invalid response from Claude CLI: {0}")]
    InvalidStream(String),

    #[error("Claude CLI process I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("failed to write streamed output: {0}")]
    Output(io::Error),
}

/// Client that delegates grounded prompt generation to the local `claude` CLI (`claude -p`).
#[derive(Debug, Clone)]
pub struct ClaudeCliClient {
    config: ClaudeCliConfig,
    resolved_path: Option<PathBuf>,
}

impl ClaudeCliClient {
    /// Creates a client and resolves the executable path using `env`.
    pub fn discover(config: ClaudeCliConfig, env: &EnvSnapshot) -> Self {
        let resolved_path = resolve_executable(&config.command, env);
        Self {
            config,
            resolved_path,
        }
    }

    /// Returns true if the configured `claude` executable was found on disk / PATH.
    pub fn is_available(&self) -> bool {
        self.resolved_path.is_some()
    }

    /// Returns the resolved executable path, if found.
    pub fn executable_path(&self) -> Option<&Path> {
        self.resolved_path.as_deref()
    }

    /// Runs `claude -p --output-format stream-json` with grounded prompts and streams text deltas.
    pub fn generate_stream(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<LlmOutcome, ClaudeError> {
        let Some(exe) = self.resolved_path.as_deref() else {
            return Err(ClaudeError::NotFound {
                command: self.config.command.clone(),
            });
        };

        let (system_prompt, user_prompt) = split_prompts(req);
        let mut system_file = NamedTempFile::new()?;
        system_file.write_all(system_prompt.as_bytes())?;
        system_file.flush()?;

        let mut cmd = Command::new(exe);
        cmd.arg("-p")
            .arg("--tools=")
            .arg("--no-session-persistence")
            .arg("--disable-slash-commands")
            .arg("--strict-mcp-config")
            .arg("--output-format")
            .arg("stream-json")
            .arg("--verbose")
            .arg("--include-partial-messages")
            .arg("--system-prompt-file")
            .arg(system_file.path());

        if !self.config.model.is_empty() {
            cmd.arg("--model").arg(&self.config.model);
        }

        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let started = Instant::now();
        let mut child = cmd.spawn()?;

        let stdin_handle = child.stdin.take();
        let stdout_handle = child.stdout.take();
        let stderr_handle = child.stderr.take();

        let (line_tx, line_rx) = mpsc::channel::<StreamMsg>();

        std::thread::scope(|scope| {
            scope.spawn(move || {
                if let Some(mut stdin) = stdin_handle {
                    let _ = stdin.write_all(user_prompt.as_bytes());
                    let _ = stdin.flush();
                }
            });

            let stderr_thread = scope.spawn(move || -> String {
                let Some(stderr) = stderr_handle else {
                    return String::new();
                };
                let mut buf = Vec::new();
                let _ = stderr.take(MAX_STDERR_BYTES as u64).read_to_end(&mut buf);
                String::from_utf8_lossy(&buf).trim().to_owned()
            });

            scope.spawn(move || {
                let Some(stdout) = stdout_handle else {
                    let _ = line_tx.send(StreamMsg::Eof);
                    return;
                };
                let mut reader = BufReader::new(stdout);
                let mut total_bytes: usize = 0;
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => {
                            let _ = line_tx.send(StreamMsg::Eof);
                            break;
                        }
                        Ok(n) => {
                            total_bytes = total_bytes.saturating_add(n);
                            if total_bytes > MAX_STDOUT_BYTES {
                                let _ = line_tx.send(StreamMsg::TooLarge);
                                break;
                            }
                            if line_tx.send(StreamMsg::Line(line.clone())).is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            let _ = line_tx.send(StreamMsg::ReadErr(err.to_string()));
                            break;
                        }
                    }
                }
            });

            let mut state = StreamState::default();
            loop {
                let elapsed = started.elapsed();
                let Some(remaining) = self.config.timeout.checked_sub(elapsed) else {
                    kill_process_tree(&mut child);
                    let _ = child.wait();
                    return Err(ClaudeError::Timeout {
                        timeout_secs: self.config.timeout.as_secs(),
                    });
                };

                match line_rx.recv_timeout(remaining) {
                    Ok(StreamMsg::Line(raw_line)) => {
                        let trimmed = raw_line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Err(err) = handle_stream_line(trimmed, &mut state, on_delta) {
                            kill_process_tree(&mut child);
                            let _ = child.wait();
                            return Err(err);
                        }
                    }
                    Ok(StreamMsg::Eof) => break,
                    Ok(StreamMsg::TooLarge) => {
                        kill_process_tree(&mut child);
                        let _ = child.wait();
                        return Err(ClaudeError::InvalidStream(
                            "Claude CLI output exceeded 16 MiB limit".to_owned(),
                        ));
                    }
                    Ok(StreamMsg::ReadErr(reason)) => {
                        kill_process_tree(&mut child);
                        let _ = child.wait();
                        return Err(ClaudeError::Io(io::Error::other(reason)));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        kill_process_tree(&mut child);
                        let _ = child.wait();
                        return Err(ClaudeError::Timeout {
                            timeout_secs: self.config.timeout.as_secs(),
                        });
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }

            let status = child.wait()?;
            let stderr_text = stderr_thread.join().unwrap_or_default();

            if state.result_is_error {
                let detail = state
                    .result_text
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| (!stderr_text.is_empty()).then_some(stderr_text))
                    .unwrap_or_else(|| format!("exit status {status}"));
                return Err(ClaudeError::ProcessFailed { detail });
            }

            if !status.success() {
                let detail = if !stderr_text.is_empty() {
                    stderr_text
                } else if let Some(err_text) = state.result_text.filter(|s| !s.trim().is_empty()) {
                    err_text
                } else {
                    format!("exit status {status}")
                };
                return Err(ClaudeError::ProcessFailed { detail });
            }

            if !state.saw_stream_deltas {
                let fallback = state
                    .result_text
                    .filter(|s| !s.is_empty())
                    .or(state.assistant_text);
                if let Some(text) = fallback {
                    on_delta(&text).map_err(ClaudeError::Output)?;
                    state.emitted_any = true;
                }
            }

            if !state.emitted_any {
                return Err(ClaudeError::InvalidStream(
                    "Claude CLI returned an empty response".to_owned(),
                ));
            }

            let model = state
                .model
                .filter(|m| !m.trim().is_empty())
                .or_else(|| (!self.config.model.is_empty()).then(|| self.config.model.clone()))
                .unwrap_or_else(|| "claude".to_owned());

            Ok(LlmOutcome {
                backend: InferenceBackend::ClaudeCli,
                model,
                eval_count: state.output_tokens,
                eval_duration: None,
                done_reason: state.stop_reason,
            })
        })
    }
}

enum StreamMsg {
    Line(String),
    Eof,
    TooLarge,
    ReadErr(String),
}

#[derive(Default)]
struct StreamState {
    model: Option<String>,
    saw_stream_deltas: bool,
    emitted_any: bool,
    assistant_text: Option<String>,
    result_text: Option<String>,
    result_is_error: bool,
    output_tokens: Option<u64>,
    stop_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ClaudeStreamLine {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    subtype: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    event: Option<StreamEventPayload>,
    #[serde(default)]
    message: Option<AssistantMessagePayload>,
    #[serde(default)]
    is_error: Option<bool>,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    stop_reason: Option<String>,
    #[serde(default)]
    usage: Option<UsagePayload>,
    #[serde(default, rename = "modelUsage")]
    model_usage: Option<BTreeMap<String, serde_json::Value>>,
}

#[derive(Debug, Deserialize)]
struct StreamEventPayload {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    delta: Option<DeltaPayload>,
}

#[derive(Debug, Deserialize)]
struct DeltaPayload {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AssistantMessagePayload {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    content: Vec<AssistantContentBlock>,
}

#[derive(Debug, Deserialize)]
struct AssistantContentBlock {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UsagePayload {
    #[serde(default)]
    output_tokens: Option<u64>,
}

fn handle_stream_line(
    line: &str,
    state: &mut StreamState,
    on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
) -> Result<(), ClaudeError> {
    let Ok(parsed) = serde_json::from_str::<ClaudeStreamLine>(line) else {
        tracing::debug!(line, "ignoring non-JSON line from claude stdout");
        return Ok(());
    };

    match parsed.kind.as_str() {
        "system" => {
            if parsed.subtype.as_deref() == Some("init")
                && let Some(model) = parsed.model
                && !model.trim().is_empty()
            {
                state.model = Some(model);
            }
        }
        "stream_event" => {
            if let Some(ev) = parsed.event
                && ev.kind == "content_block_delta"
                && let Some(delta) = ev.delta
                && delta.kind == "text_delta"
                && let Some(text) = delta.text
                && !text.is_empty()
            {
                state.saw_stream_deltas = true;
                state.emitted_any = true;
                on_delta(&text).map_err(ClaudeError::Output)?;
            }
        }
        "assistant" => {
            if let Some(msg) = parsed.message {
                if state.model.is_none()
                    && let Some(model) = msg.model
                    && !model.trim().is_empty()
                {
                    state.model = Some(model);
                }
                let joined: String = msg
                    .content
                    .into_iter()
                    .filter(|b| b.kind == "text")
                    .filter_map(|b| b.text)
                    .collect();
                if !joined.is_empty() {
                    state.assistant_text = Some(joined);
                }
            }
        }
        "result" => {
            if parsed.is_error == Some(true) {
                state.result_is_error = true;
            }
            if let Some(res) = parsed.result {
                state.result_text = Some(res);
            }
            if let Some(reason) = parsed.stop_reason {
                state.stop_reason = Some(reason);
            }
            if let Some(tokens) = parsed.usage.and_then(|u| u.output_tokens) {
                state.output_tokens = Some(tokens);
            }
            if state.model.is_none()
                && let Some(usage_map) = parsed.model_usage
                && let Some(first_model) = usage_map.keys().next()
            {
                state.model = Some(first_model.clone());
            }
        }
        _ => {}
    }

    Ok(())
}

fn split_prompts(req: &ChatRequest) -> (String, String) {
    let mut system = String::new();
    let mut user = String::new();
    for msg in &req.messages {
        match msg.role {
            Role::System => {
                if !system.is_empty() {
                    system.push_str("\n\n");
                }
                system.push_str(&msg.content);
            }
            Role::User => {
                if !user.is_empty() {
                    user.push_str("\n\n");
                }
                user.push_str(&msg.content);
            }
            Role::Assistant => {}
        }
    }
    (system, user)
}

fn kill_process_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Resolves `command` to a runnable file path using explicit path rules or `PATH` (+ `PATHEXT` on Windows).
pub fn resolve_executable(command: &str, env: &EnvSnapshot) -> Option<PathBuf> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }

    let raw = Path::new(trimmed);
    if trimmed.contains('/') || trimmed.contains('\\') || raw.components().count() > 1 {
        return resolve_candidate(raw);
    }

    let path_val = env
        .get("PATH")
        .map(std::ffi::OsString::from)
        .or_else(|| std::env::var_os("PATH"))?;

    for dir in std::env::split_paths(&path_val) {
        if let Some(found) = resolve_candidate(&dir.join(trimmed)) {
            return Some(found);
        }
    }

    None
}

fn resolve_candidate(base: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if base.extension().is_some() {
            return is_executable_file(base).then(|| base.to_path_buf());
        }
        for ext in ["exe", "cmd", "bat", "com"] {
            let candidate = base.with_extension(ext);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    #[cfg(not(windows))]
    {
        is_executable_file(base).then(|| base.to_path_buf())
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
    }

    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::{StreamState, handle_stream_line, resolve_executable, split_prompts};
    use crate::env::EnvSnapshot;
    use crate::ollama::chat::{ChatMessage, ChatOptions, ChatRequest, Role};
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn stream_parser_collects_text_deltas_without_duplicating_assistant_or_result() {
        let lines = [
            r#"{"type":"system","subtype":"init","model":"claude-opus-5-5"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Open "}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Settings [1]."}}}"#,
            r#"{"type":"assistant","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"Open Settings [1]."}]}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Open Settings [1].","stop_reason":"end_turn","usage":{"output_tokens":7}}"#,
        ];

        let mut state = StreamState::default();
        let mut streamed = String::new();
        for line in lines {
            handle_stream_line(line, &mut state, &mut |delta| {
                streamed.push_str(delta);
                Ok(())
            })
            .expect("parse line");
        }

        assert_eq!(streamed, "Open Settings [1].");
        assert!(state.saw_stream_deltas);
        assert_eq!(state.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(state.output_tokens, Some(7));
        assert_eq!(state.stop_reason.as_deref(), Some("end_turn"));
        assert!(!state.result_is_error);
    }

    #[test]
    fn split_prompts_separates_system_and_user_messages() {
        let req = ChatRequest {
            model: "llama3.2".to_owned(),
            messages: vec![
                ChatMessage {
                    role: Role::System,
                    content: "Sys rules".to_owned(),
                },
                ChatMessage {
                    role: Role::User,
                    content: "User question".to_owned(),
                },
            ],
            options: ChatOptions::default(),
        };
        let (sys, user) = split_prompts(&req);
        assert_eq!(sys, "Sys rules");
        assert_eq!(user, "User question");
    }

    #[test]
    fn resolve_executable_finds_platform_script_and_rejects_missing() {
        let dir = tempdir().expect("tempdir");
        #[cfg(windows)]
        let file = dir.path().join("mock-claude.cmd");
        #[cfg(not(windows))]
        let file = dir.path().join("mock-claude");

        fs::write(&file, "@echo off\r\n").expect("write mock");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&file).expect("meta").permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&file, perms).expect("chmod");
        }

        let env = EnvSnapshot::from_pairs([("PATH", dir.path().to_str().expect("utf8 path"))]);
        let found = resolve_executable("mock-claude", &env);
        assert_eq!(found.as_deref(), Some(file.as_path()));
        assert!(resolve_executable("__missing_claude_bin__", &env).is_none());
    }
}
