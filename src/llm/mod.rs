pub mod claude;
pub mod routing;

use std::io;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ollama::chat::{ChatOutcome, ChatRequest};
use crate::ollama::{OllamaClient, OllamaError};
use crate::rag::answer::ChatBackend;

use self::claude::ClaudeError;

/// Which inference backend actually generated an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InferenceBackend {
    LocalOllama,
    ClaudeCli,
}

impl InferenceBackend {
    /// Returns the human-readable label for the `"AI inference:"` footer line.
    pub fn display_label(self) -> &'static str {
        match self {
            Self::LocalOllama => "Local Ollama",
            Self::ClaudeCli => "Claude Code",
        }
    }

    /// Returns the structured JSON `"inference"` identifier.
    pub fn as_json_str(self) -> &'static str {
        match self {
            Self::LocalOllama => "local_ollama",
            Self::ClaudeCli => "claude_cli",
        }
    }
}

/// Completion metadata returned by an [`LlmProvider`] after streaming finishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmOutcome {
    pub backend: InferenceBackend,
    pub model: String,
    pub eval_count: Option<u64>,
    pub eval_duration: Option<u64>,
    pub done_reason: Option<String>,
}

/// Errors produced by [`LlmProvider`] implementations.
#[derive(Debug, Error)]
pub enum LlmError {
    #[error(transparent)]
    Ollama(#[from] OllamaError),

    #[error(transparent)]
    Claude(#[from] ClaudeError),

    #[error("failed to write streamed output: {0}")]
    Output(#[from] io::Error),

    #[error("{0}")]
    Unavailable(String),
}

impl LlmError {
    /// Returns true when the error represents a broken downstream stdout pipe.
    pub fn is_broken_pipe(&self) -> bool {
        match self {
            Self::Ollama(OllamaError::Output(err))
            | Self::Claude(ClaudeError::Output(err))
            | Self::Output(err) => err.kind() == io::ErrorKind::BrokenPipe,
            _ => false,
        }
    }
}

/// Streaming chat generation provider implemented by local Ollama, Claude CLI, and routers.
pub trait LlmProvider {
    fn generate_stream(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<LlmOutcome, LlmError>;
}

impl LlmProvider for OllamaClient {
    fn generate_stream(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<LlmOutcome, LlmError> {
        let outcome = self.chat_stream(req, on_delta)?;
        Ok(outcome_from_ollama(req, outcome))
    }
}

/// Adapter exposing any legacy [`ChatBackend`] as an [`LlmProvider`].
pub struct ChatBackendProvider<'a, T: ?Sized>(pub &'a T);

impl<T: ChatBackend + ?Sized> LlmProvider for ChatBackendProvider<'_, T> {
    fn generate_stream(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<LlmOutcome, LlmError> {
        let outcome = self.0.chat_stream(req, on_delta)?;
        Ok(outcome_from_ollama(req, outcome))
    }
}

fn outcome_from_ollama(req: &ChatRequest, outcome: ChatOutcome) -> LlmOutcome {
    LlmOutcome {
        backend: InferenceBackend::LocalOllama,
        model: req.model.clone(),
        eval_count: outcome.eval_count,
        eval_duration: outcome.eval_duration,
        done_reason: outcome.done_reason,
    }
}
