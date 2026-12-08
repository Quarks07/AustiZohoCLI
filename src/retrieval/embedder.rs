use thiserror::Error;

use crate::ollama::{OllamaClient, OllamaError, model_matches};
use crate::storage::StorageError;

/// Prefix required by `nomic-embed-text` for document chunks.
pub const DOCUMENT_PREFIX: &str = "search_document: ";

/// Prefix required by `nomic-embed-text` for search queries.
pub const QUERY_PREFIX: &str = "search_query: ";

/// Hard character limit (including prefix) for a single embedding input.
pub const MAX_EMBED_INPUT_CHARS: usize = 2400;

/// Errors returned by an [`EmbeddingProvider`].
#[derive(Debug, Error)]
pub enum EmbedError {
    #[error(transparent)]
    Ollama(#[from] OllamaError),

    #[error("embedding input {index} is {chars} chars; the limit is {max}")]
    InputTooLong {
        index: usize,
        chars: usize,
        max: usize,
    },

    #[error("embedding input {index} must not be empty")]
    EmptyInput { index: usize },

    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Abstraction over text embedding providers so retrieval services can be tested offline.
pub trait EmbeddingProvider {
    fn model_name(&self) -> &str;
    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError>;
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError>;
}

/// Embedding provider backed by a loopback [`OllamaClient`].
#[derive(Debug, Clone)]
pub struct OllamaEmbedder {
    client: OllamaClient,
    model: String,
}

impl OllamaEmbedder {
    /// Creates an [`OllamaEmbedder`] targeting `model` via `client`.
    pub fn new(client: OllamaClient, model: impl Into<String>) -> Self {
        Self {
            client,
            model: model.into(),
        }
    }
}

impl EmbeddingProvider for OllamaEmbedder {
    fn model_name(&self) -> &str {
        &self.model
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let prepared = texts
            .iter()
            .enumerate()
            .map(|(index, text)| prepare_input(text, DOCUMENT_PREFIX, index))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self.client.embed(&self.model, &prepared)?)
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        let prepared = prepare_input(text, QUERY_PREFIX, 0)?;
        let vectors = self.client.embed(&self.model, &[prepared])?;
        vectors.into_iter().next().ok_or_else(|| {
            EmbedError::Ollama(OllamaError::InvalidResponse(
                "Ollama returned 0 embeddings for 1 inputs".to_owned(),
            ))
        })
    }
}

fn prepare_input(text: &str, prefix: &str, index: usize) -> Result<String, EmbedError> {
    let body = text.strip_prefix(prefix).unwrap_or(text);
    if body.trim().is_empty() {
        return Err(EmbedError::EmptyInput { index });
    }
    let formatted = if text.starts_with(prefix) {
        text.to_owned()
    } else {
        format!("{prefix}{text}")
    };
    let chars = formatted.chars().count();
    if chars > MAX_EMBED_INPUT_CHARS {
        return Err(EmbedError::InputTooLong {
            index,
            chars,
            max: MAX_EMBED_INPUT_CHARS,
        });
    }
    Ok(formatted)
}

/// Looks up the installed digest for `model` via `GET /api/tags` and [`model_matches`].
pub fn model_digest(client: &OllamaClient, model: &str) -> Result<Option<String>, OllamaError> {
    let models = client.list_models()?;
    Ok(models
        .into_iter()
        .find(|entry| model_matches(model, &entry.name))
        .and_then(|entry| entry.digest)
        .map(|digest| digest.trim().to_owned())
        .filter(|digest| !digest.is_empty()))
}
