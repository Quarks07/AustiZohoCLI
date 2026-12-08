pub mod answer;
pub mod citations;
pub mod prompt;
pub mod render;

use serde::{Deserialize, Serialize};

/// Mode controlling prompt instructions and output metadata for RAG answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnswerMode {
    Ask,
    Explain,
}
