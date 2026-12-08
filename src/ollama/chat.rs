use std::io::{self, BufRead, BufReader, Read};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::{OllamaClient, OllamaError, classify_send_error, has_io_error_kind};

/// Default context window size sent in chat options.
pub const DEFAULT_NUM_CTX: u32 = 8192;

/// Default sampling temperature sent in chat options.
pub const DEFAULT_TEMPERATURE: f64 = 0.2;

/// Maximum bytes accepted from a non-2xx error response body (64 KiB).
const MAX_ERROR_BYTES: usize = 64 * 1024;

/// Maximum bytes allowed for a single NDJSON stream line (1 MiB).
const MAX_LINE_BYTES: usize = 1024 * 1024;

/// Maximum total bytes allowed for a streaming chat response (16 MiB).
const MAX_STREAM_BYTES: usize = 16 * 1024 * 1024;

/// Role of a message in an Ollama `/api/chat` conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

/// Single chat message in an Ollama `/api/chat` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

/// Model generation options for `/api/chat`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChatOptions {
    pub num_ctx: u32,
    pub temperature: f64,
}

impl Default for ChatOptions {
    fn default() -> Self {
        Self {
            num_ctx: DEFAULT_NUM_CTX,
            temperature: DEFAULT_TEMPERATURE,
        }
    }
}

/// Request payload parameters for `OllamaClient::chat_stream`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub options: ChatOptions,
}

/// Completion metadata returned when the Ollama stream finishes with `"done": true`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChatOutcome {
    pub eval_count: Option<u64>,
    pub eval_duration: Option<u64>,
    pub done_reason: Option<String>,
}

#[derive(Debug, Serialize)]
struct WireChatRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    stream: bool,
    think: bool,
    options: ChatOptions,
}

impl<'a> From<&'a ChatRequest> for WireChatRequest<'a> {
    fn from(req: &'a ChatRequest) -> Self {
        Self {
            model: &req.model,
            messages: &req.messages,
            stream: true,
            think: false,
            options: req.options,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ErrorEnvelope {
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StreamChunk {
    #[serde(default)]
    message: Option<StreamMessage>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    done_reason: Option<String>,
    #[serde(default)]
    eval_count: Option<u64>,
    #[serde(default)]
    eval_duration: Option<u64>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StreamMessage {
    #[serde(default)]
    content: Option<String>,
}

impl OllamaClient {
    /// Streams a chat completion from `POST /api/chat`, invoking `on_delta` for each
    /// non-empty `message.content` chunk while ignoring any `thinking` fields.
    pub fn chat_stream(
        &self,
        request: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<ChatOutcome, OllamaError> {
        let url = self.endpoint.url_for("/api/chat")?;
        let wire_request = WireChatRequest::from(request);
        let started = Instant::now();

        let response = match self.client.post(url).json(&wire_request).send() {
            Ok(resp) => resp,
            Err(err) => {
                let elapsed_ms = started.elapsed().as_millis();
                tracing::debug!(
                    method = "POST",
                    path = "/api/chat",
                    elapsed_ms,
                    error = %err,
                    "ollama chat request failed"
                );
                return Err(classify_send_error(&err));
            }
        };

        let status = response.status();
        let elapsed_ms = started.elapsed().as_millis();
        tracing::debug!(
            method = "POST",
            path = "/api/chat",
            status = status.as_u16(),
            elapsed_ms,
            "ollama chat response headers received"
        );

        if status.is_redirection() {
            return Err(OllamaError::Redirect {
                status: status.as_u16(),
            });
        }

        if !status.is_success() {
            return Err(read_error_response(response, status.as_u16()));
        }

        read_ndjson_stream(response, on_delta)
    }
}

fn read_error_response(response: reqwest::blocking::Response, status: u16) -> OllamaError {
    let mut buf = Vec::new();
    let mut limited = response.take((MAX_ERROR_BYTES + 1) as u64);
    if limited.read_to_end(&mut buf).is_ok()
        && buf.len() <= MAX_ERROR_BYTES
        && let Ok(parsed) = serde_json::from_slice::<ErrorEnvelope>(&buf)
        && let Some(msg) = parsed.error
        && !msg.trim().is_empty()
    {
        return OllamaError::Server(msg);
    }
    OllamaError::Http { status }
}

fn read_ndjson_stream<R: Read>(
    reader: R,
    on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
) -> Result<ChatOutcome, OllamaError> {
    let mut buf_reader = BufReader::new(reader);
    let mut line_buf = Vec::new();
    let mut total_bytes: usize = 0;

    loop {
        let remaining = MAX_STREAM_BYTES - total_bytes;
        let line_cap = MAX_LINE_BYTES.min(remaining) + 1;
        line_buf.clear();

        let bytes_read = match (&mut buf_reader)
            .take(line_cap as u64)
            .read_until(b'\n', &mut line_buf)
        {
            Ok(n) => n,
            Err(err) => {
                if err.kind() == io::ErrorKind::TimedOut
                    || has_io_error_kind(&err, io::ErrorKind::TimedOut)
                {
                    return Err(OllamaError::Unreachable("timed out".to_owned()));
                }
                return Err(OllamaError::InvalidResponse(format!(
                    "failed to read chat stream: {err}"
                )));
            }
        };

        if bytes_read == 0 {
            return Err(OllamaError::InvalidResponse(
                "chat stream ended before done".to_owned(),
            ));
        }

        if line_buf.len() > MAX_LINE_BYTES {
            return Err(OllamaError::InvalidResponse(format!(
                "chat stream line exceeded {MAX_LINE_BYTES} byte limit"
            )));
        }

        total_bytes += bytes_read;
        if total_bytes > MAX_STREAM_BYTES {
            return Err(OllamaError::InvalidResponse(format!(
                "chat stream exceeded {MAX_STREAM_BYTES} byte limit"
            )));
        }

        let line_str = std::str::from_utf8(&line_buf).map_err(|err| {
            OllamaError::InvalidResponse(format!("invalid UTF-8 in chat stream: {err}"))
        })?;
        let trimmed = line_str.trim();
        if trimmed.is_empty() {
            continue;
        }

        let chunk: StreamChunk = serde_json::from_str(trimmed).map_err(|err| {
            OllamaError::InvalidResponse(format!("malformed JSON in chat stream: {err}"))
        })?;

        if let Some(error_msg) = chunk.error {
            return Err(OllamaError::Server(error_msg));
        }

        if let Some(message) = chunk.message
            && let Some(content) = message.content
            && !content.is_empty()
        {
            on_delta(&content).map_err(OllamaError::Output)?;
        }

        if chunk.done {
            return Ok(ChatOutcome {
                eval_count: chunk.eval_count,
                eval_duration: chunk.eval_duration,
                done_reason: chunk.done_reason,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ChatMessage, ChatOptions, ChatRequest, Role, WireChatRequest};

    #[test]
    fn chat_options_defaults_match_spec() {
        let opts = ChatOptions::default();
        assert_eq!(opts.num_ctx, 8192);
        assert!((opts.temperature - 0.2).abs() < 1e-12);
    }

    #[test]
    fn chat_request_serializes_lowercase_roles_and_wire_flags() {
        let req = ChatRequest {
            model: "llama3.2".to_owned(),
            messages: vec![
                ChatMessage {
                    role: Role::System,
                    content: "sys".to_owned(),
                },
                ChatMessage {
                    role: Role::User,
                    content: "usr".to_owned(),
                },
                ChatMessage {
                    role: Role::Assistant,
                    content: "ast".to_owned(),
                },
            ],
            options: ChatOptions::default(),
        };

        let val = serde_json::to_value(&req).expect("serialize ChatRequest");
        assert_eq!(val["model"], "llama3.2");
        assert_eq!(val["messages"][0]["role"], "system");
        assert_eq!(val["messages"][1]["role"], "user");
        assert_eq!(val["messages"][2]["role"], "assistant");
        assert_eq!(val["options"]["num_ctx"], 8192);
        assert_eq!(val["options"]["temperature"], 0.2);

        let wire = serde_json::to_value(WireChatRequest::from(&req)).expect("serialize wire");
        assert_eq!(wire["stream"], true);
        assert_eq!(wire["think"], false);
        assert_eq!(wire["model"], "llama3.2");
        assert_eq!(wire["messages"], val["messages"]);
        assert_eq!(wire["options"], val["options"]);
    }
}
