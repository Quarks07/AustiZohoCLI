use std::io;

use crate::config::LlmBackend;
use crate::ollama::chat::ChatRequest;
use crate::ollama::{self, OllamaClient};

use super::claude::ClaudeCliClient;
use super::{LlmError, LlmOutcome, LlmProvider};

/// Routes chat generation across Claude CLI and local Ollama according to config and `--local-only`.
pub struct RoutedLlmProvider<'a> {
    pub backend: LlmBackend,
    pub local_only: bool,
    pub claude: Option<&'a ClaudeCliClient>,
    pub ollama: Option<&'a OllamaClient>,
}

impl LlmProvider for RoutedLlmProvider<'_> {
    fn generate_stream(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<LlmOutcome, LlmError> {
        let effective = if self.local_only {
            LlmBackend::Ollama
        } else {
            self.backend
        };

        match effective {
            LlmBackend::Ollama => self.call_ollama(req, on_delta),
            LlmBackend::Claude => self.call_claude(req, on_delta),
            LlmBackend::Auto => {
                if let Some(claude) = self.claude
                    && claude.is_available()
                {
                    let mut emitted_any = false;
                    let mut wrapped_delta = |delta: &str| -> io::Result<()> {
                        if !delta.is_empty() {
                            emitted_any = true;
                        }
                        on_delta(delta)
                    };

                    match claude.generate_stream(req, &mut wrapped_delta) {
                        Ok(outcome) => return Ok(outcome),
                        Err(err) => {
                            if emitted_any || matches!(err, super::claude::ClaudeError::Output(_)) {
                                return Err(LlmError::Claude(err));
                            }
                            tracing::debug!(
                                error = %err,
                                "Claude CLI unavailable or failed before streaming; falling back to local Ollama"
                            );
                        }
                    }
                } else {
                    tracing::debug!("Claude CLI not found; falling back to local Ollama");
                }

                self.call_ollama(req, on_delta)
            }
        }
    }
}

impl RoutedLlmProvider<'_> {
    fn call_claude(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<LlmOutcome, LlmError> {
        let Some(claude) = self.claude else {
            return Err(LlmError::Unavailable(
                "Claude CLI is not configured".to_owned(),
            ));
        };
        Ok(claude.generate_stream(req, on_delta)?)
    }

    fn call_ollama(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<LlmOutcome, LlmError> {
        let Some(client) = self.ollama else {
            return Err(LlmError::Unavailable(
                "Local Ollama is not configured".to_owned(),
            ));
        };

        let installed = client.list_models()?;
        if !ollama::has_model(&installed, &req.model) {
            return Err(LlmError::Unavailable(format!(
                "Chat model `{}` is not installed in Ollama. Fix: ollama pull {}",
                req.model, req.model
            )));
        }

        let outcome = client.chat_stream(req, on_delta)?;
        Ok(LlmOutcome {
            backend: super::InferenceBackend::LocalOllama,
            model: req.model.clone(),
            eval_count: outcome.eval_count,
            eval_duration: outcome.eval_duration,
            done_reason: outcome.done_reason,
        })
    }
}
