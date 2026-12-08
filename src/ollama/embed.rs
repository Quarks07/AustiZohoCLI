use std::io::{self, Read};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::{OllamaClient, OllamaError, classify_send_error};

/// Maximum HTTP response body size accepted from `POST /api/embed` (32 MiB).
const MAX_EMBED_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

/// Context window size sent on every embedding request.
const EMBED_NUM_CTX: u32 = 2048;

#[derive(Serialize)]
struct EmbedRequest<'a> {
    model: &'a str,
    input: &'a [String],
    truncate: bool,
    options: EmbedOptions,
}

#[derive(Serialize)]
struct EmbedOptions {
    num_ctx: u32,
}

#[derive(Deserialize)]
struct RawEmbedResponse {
    embeddings: Option<Vec<Vec<f64>>>,
}

impl OllamaClient {
    /// Requests embeddings from `POST /api/embed` and validates the returned vectors.
    pub fn embed(&self, model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>, OllamaError> {
        if model.trim().is_empty() {
            return Err(OllamaError::InvalidResponse(
                "embedding model must not be empty".to_owned(),
            ));
        }
        if inputs.is_empty() {
            return Err(OllamaError::InvalidResponse(
                "embedding inputs must not be empty".to_owned(),
            ));
        }
        for (index, input) in inputs.iter().enumerate() {
            if input.trim().is_empty() {
                return Err(OllamaError::InvalidResponse(format!(
                    "embedding input {index} must not be empty"
                )));
            }
        }

        let request = EmbedRequest {
            model,
            input: inputs,
            truncate: false,
            options: EmbedOptions {
                num_ctx: EMBED_NUM_CTX,
            },
        };

        let body = self.post_capped("/api/embed", &request)?;
        let raw: RawEmbedResponse = serde_json::from_slice(&body)
            .map_err(|err| OllamaError::InvalidResponse(format!("malformed JSON: {err}")))?;
        let raw_embeddings = raw
            .embeddings
            .ok_or_else(|| OllamaError::InvalidResponse("missing embeddings field".to_owned()))?;

        validate_and_convert_embeddings(&raw_embeddings, inputs.len())
    }

    fn post_capped<T: Serialize>(&self, path: &str, payload: &T) -> Result<Vec<u8>, OllamaError> {
        let url = self.endpoint.url_for(path)?;
        let started = Instant::now();
        // Uses the client's default request timeout rather than `probe_timeout`.
        let response = match self.client.post(url).json(payload).send() {
            Ok(resp) => resp,
            Err(err) => {
                let elapsed_ms = started.elapsed().as_millis();
                tracing::debug!(
                    method = "POST",
                    path,
                    elapsed_ms,
                    error = %err,
                    "ollama request failed"
                );
                return Err(classify_send_error(&err));
            }
        };

        let status = response.status();
        let elapsed_ms = started.elapsed().as_millis();
        tracing::debug!(
            method = "POST",
            path,
            status = status.as_u16(),
            elapsed_ms,
            "ollama request completed"
        );

        if status.is_redirection() {
            return Err(OllamaError::Redirect {
                status: status.as_u16(),
            });
        }
        if !status.is_success() {
            return Err(OllamaError::Http {
                status: status.as_u16(),
            });
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_EMBED_RESPONSE_BYTES as u64)
        {
            return Err(OllamaError::InvalidResponse(format!(
                "response exceeded {MAX_EMBED_RESPONSE_BYTES} byte limit"
            )));
        }

        let mut buf = Vec::new();
        let mut limited = response.take((MAX_EMBED_RESPONSE_BYTES + 1) as u64);
        if let Err(err) = limited.read_to_end(&mut buf) {
            if err.kind() == io::ErrorKind::TimedOut {
                return Err(OllamaError::Unreachable("timed out".to_owned()));
            }
            return Err(OllamaError::InvalidResponse(format!(
                "failed to read response body: {err}"
            )));
        }
        if buf.len() > MAX_EMBED_RESPONSE_BYTES {
            return Err(OllamaError::InvalidResponse(format!(
                "response exceeded {MAX_EMBED_RESPONSE_BYTES} byte limit"
            )));
        }
        Ok(buf)
    }
}

fn validate_and_convert_embeddings(
    raw_embeddings: &[Vec<f64>],
    expected_count: usize,
) -> Result<Vec<Vec<f32>>, OllamaError> {
    if raw_embeddings.len() != expected_count {
        return Err(OllamaError::InvalidResponse(format!(
            "Ollama returned {} embeddings for {expected_count} inputs",
            raw_embeddings.len()
        )));
    }

    let mut expected_dims: Option<usize> = None;
    let mut converted_batch = Vec::with_capacity(raw_embeddings.len());

    for (vec_idx, raw_vec) in raw_embeddings.iter().enumerate() {
        if raw_vec.is_empty() {
            return Err(OllamaError::InvalidResponse(format!(
                "embedding {vec_idx} is empty"
            )));
        }
        match expected_dims {
            None => expected_dims = Some(raw_vec.len()),
            Some(dims) if raw_vec.len() != dims => {
                return Err(OllamaError::InvalidResponse(format!(
                    "embedding {vec_idx} has {} dimensions, expected {dims}",
                    raw_vec.len()
                )));
            }
            Some(_) => {}
        }

        let mut converted = Vec::with_capacity(raw_vec.len());
        for (dim_idx, &val) in raw_vec.iter().enumerate() {
            if !val.is_finite() || val.abs() > f64::from(f32::MAX) {
                return Err(OllamaError::InvalidResponse(format!(
                    "embedding {vec_idx}[{dim_idx}] is non-finite or exceeds f32::MAX: {val}"
                )));
            }
            let narrowed = val as f32;
            if !narrowed.is_finite() {
                return Err(OllamaError::InvalidResponse(format!(
                    "embedding {vec_idx}[{dim_idx}] overflows f32: {val}"
                )));
            }
            converted.push(narrowed);
        }
        converted_batch.push(converted);
    }

    Ok(converted_batch)
}
