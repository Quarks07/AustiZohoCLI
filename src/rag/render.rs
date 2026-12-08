use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::llm::InferenceBackend;
use crate::rag::AnswerMode;

/// Groundedness classification of a generated answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseType {
    DocumentationGrounded,
    InsufficientDocumentation,
}

/// Source citation metadata rendered in the footer and JSON output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceView {
    pub id: u32,
    pub title: String,
    pub section_path: String,
    pub url: String,
    pub score: f64,
}

/// Complete view model for an `ask` or `explain` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswerView {
    pub question: String,
    pub mode: AnswerMode,
    pub body: String,
    pub response_type: ResponseType,
    pub sources: Vec<SourceView>,
    pub model: String,
    pub inference: InferenceBackend,
}

/// Renders the terminal header banner and following blank line.
pub fn render_header(_mode: AnswerMode) -> String {
    "S247 \u{2014} Documentation Assistant\n\n".to_owned()
}

/// Returns the section portion to display beside `title` in human output, if any.
pub fn display_section<'a>(title: &str, section_path: &'a str) -> Option<&'a str> {
    if section_path.is_empty() || section_path == title {
        return None;
    }
    if let Some(rest) = section_path
        .strip_prefix(title)
        .and_then(|s| s.strip_prefix(" > "))
    {
        return (!rest.is_empty()).then_some(rest);
    }
    Some(section_path)
}

/// Renders the sources section and inference footer according to SPEC 12.3.
pub fn render_footer(view: &AnswerView) -> String {
    let mut out = String::from("\n");
    let mut sorted_sources: Vec<&SourceView> = view.sources.iter().collect();
    sorted_sources.sort_by_key(|s| s.id);

    if !sorted_sources.is_empty() {
        let heading = match view.response_type {
            ResponseType::DocumentationGrounded => "Sources:",
            ResponseType::InsufficientDocumentation => "Closest documentation sections:",
        };
        out.push_str(heading);
        out.push('\n');

        for source in sorted_sources {
            match display_section(&source.title, &source.section_path) {
                Some(section) => {
                    let _ = writeln!(out, "[{}] {} \u{2014} {}", source.id, source.title, section);
                }
                None => {
                    let _ = writeln!(out, "[{}] {}", source.id, source.title);
                }
            }
            let _ = writeln!(out, "    {}", source.url);
        }
        out.push('\n');
    }

    let response_label = match view.response_type {
        ResponseType::DocumentationGrounded => "Documentation-grounded",
        ResponseType::InsufficientDocumentation => "Insufficient documentation",
    };

    let _ = writeln!(
        out,
        "AI inference: {} ({})",
        view.inference.display_label(),
        view.model
    );
    let _ = writeln!(out, "Response type: {response_label}");
    out
}

/// Renders the structured JSON representation of an [`AnswerView`].
pub fn render_json(view: &AnswerView) -> serde_json::Value {
    let mut sorted_sources: Vec<&SourceView> = view.sources.iter().collect();
    sorted_sources.sort_by_key(|s| s.id);

    json!({
        "question": view.question,
        "mode": view.mode,
        "answer": view.body,
        "response_type": view.response_type,
        "sources": sorted_sources,
        "model": view.model,
        "inference": view.inference.as_json_str(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        AnswerView, ResponseType, SourceView, display_section, render_footer, render_header,
        render_json,
    };
    use crate::llm::InferenceBackend;
    use crate::rag::AnswerMode;

    #[test]
    fn header_is_identical_for_ask_and_explain() {
        let expected = "S247 — Documentation Assistant\n\n";
        assert_eq!(render_header(AnswerMode::Ask), expected);
        assert_eq!(render_header(AnswerMode::Explain), expected);
    }

    #[test]
    fn footer_with_two_sources_sorts_by_id_and_omits_duplicate_section() {
        let view = AnswerView {
            question: "How do I configure alerts?".to_owned(),
            mode: AnswerMode::Ask,
            body: "Configure alert settings [1, 2].\n".to_owned(),
            response_type: ResponseType::DocumentationGrounded,
            sources: vec![
                SourceView {
                    id: 2,
                    title: "Notification profiles".to_owned(),
                    section_path: "Notification profiles".to_owned(),
                    url: "https://www.site24x7.com/help/admin/notification-profiles.html"
                        .to_owned(),
                    score: 0.78,
                },
                SourceView {
                    id: 1,
                    title: "Alert settings".to_owned(),
                    section_path: "Admin > Configuration profiles > Alert settings".to_owned(),
                    url: "https://www.site24x7.com/help/admin/configuration-profiles/alert-settings.html"
                        .to_owned(),
                    score: 0.89,
                },
            ],
            model: "llama3.2".to_owned(),
            inference: InferenceBackend::LocalOllama,
        };

        let expected = "\nSources:\n\
[1] Alert settings — Admin > Configuration profiles > Alert settings\n    \
https://www.site24x7.com/help/admin/configuration-profiles/alert-settings.html\n\
[2] Notification profiles\n    \
https://www.site24x7.com/help/admin/notification-profiles.html\n\n\
AI inference: Local Ollama (llama3.2)\n\
Response type: Documentation-grounded\n";

        assert_eq!(render_footer(&view), expected);
    }

    #[test]
    fn footer_insufficient_with_no_sources_omits_sources_block() {
        let view = AnswerView {
            question: "What is quantum monitoring?".to_owned(),
            mode: AnswerMode::Ask,
            body: "I could not find this in the Site24x7 documentation available to me.\n"
                .to_owned(),
            response_type: ResponseType::InsufficientDocumentation,
            sources: Vec::new(),
            model: "llama3.2".to_owned(),
            inference: InferenceBackend::LocalOllama,
        };

        let expected = "\nAI inference: Local Ollama (llama3.2)\n\
Response type: Insufficient documentation\n";

        assert_eq!(render_footer(&view), expected);
    }

    #[test]
    fn footer_insufficient_with_sources_uses_closest_sections_heading() {
        let view = AnswerView {
            question: "Something obscure".to_owned(),
            mode: AnswerMode::Explain,
            body: "I could not find this in the Site24x7 documentation available to me.\n"
                .to_owned(),
            response_type: ResponseType::InsufficientDocumentation,
            sources: vec![SourceView {
                id: 1,
                title: "Server Monitor".to_owned(),
                section_path: "Server > Overview".to_owned(),
                url: "https://www.site24x7.com/help/server/overview.html".to_owned(),
                score: 0.42,
            }],
            model: "qwen3.5:4b".to_owned(),
            inference: InferenceBackend::LocalOllama,
        };

        let expected = "\nClosest documentation sections:\n\
[1] Server Monitor — Server > Overview\n    \
https://www.site24x7.com/help/server/overview.html\n\n\
AI inference: Local Ollama (qwen3.5:4b)\n\
Response type: Insufficient documentation\n";

        assert_eq!(render_footer(&view), expected);
    }

    #[test]
    fn json_output_matches_schema() {
        let view = AnswerView {
            question: "Explain alert settings".to_owned(),
            mode: AnswerMode::Explain,
            body: "Alert settings control notifications [1].".to_owned(),
            response_type: ResponseType::DocumentationGrounded,
            sources: vec![SourceView {
                id: 1,
                title: "Alert settings".to_owned(),
                section_path: "Admin > Alert settings".to_owned(),
                url: "https://www.site24x7.com/help/admin/alert-settings.html".to_owned(),
                score: 0.91,
            }],
            model: "llama3.2".to_owned(),
            inference: InferenceBackend::LocalOllama,
        };

        assert_eq!(
            render_json(&view),
            json!({
                "question": "Explain alert settings",
                "mode": "explain",
                "answer": "Alert settings control notifications [1].",
                "response_type": "documentation_grounded",
                "sources": [{
                    "id": 1,
                    "title": "Alert settings",
                    "section_path": "Admin > Alert settings",
                    "url": "https://www.site24x7.com/help/admin/alert-settings.html",
                    "score": 0.91
                }],
                "model": "llama3.2",
                "inference": "local_ollama"
            })
        );
    }

    #[test]
    fn display_section_handles_empty_equal_prefixed_and_distinct() {
        assert_eq!(display_section("Alert settings", ""), None);
        assert_eq!(display_section("Alert settings", "Alert settings"), None);
        assert_eq!(
            display_section(
                "How to install the Windows Full-stack agent",
                "How to install the Windows Full-stack agent > Installation steps"
            ),
            Some("Installation steps")
        );
        assert_eq!(
            display_section("Alert", "Alert settings > Steps"),
            Some("Alert settings > Steps")
        );
        assert_eq!(
            display_section("Alert settings", "Admin > Alert settings"),
            Some("Admin > Alert settings")
        );
        assert_eq!(display_section("Alert settings", "Alert settings > "), None);
    }

    #[test]
    fn footer_strips_title_prefix_while_json_keeps_raw_section_path() {
        let view = AnswerView {
            question: "How do I install the Windows agent?".to_owned(),
            mode: AnswerMode::Ask,
            body: "Follow the steps [1].\n".to_owned(),
            response_type: ResponseType::DocumentationGrounded,
            sources: vec![SourceView {
                id: 1,
                title: "How to install the Windows Full-stack agent".to_owned(),
                section_path: "How to install the Windows Full-stack agent > Installation steps"
                    .to_owned(),
                url: "https://www.site24x7.com/help/server/windows-agent.html".to_owned(),
                score: 0.92,
            }],
            model: "llama3.2".to_owned(),
            inference: InferenceBackend::LocalOllama,
        };

        let expected = "\nSources:\n\
[1] How to install the Windows Full-stack agent — Installation steps\n    \
https://www.site24x7.com/help/server/windows-agent.html\n\n\
AI inference: Local Ollama (llama3.2)\n\
Response type: Documentation-grounded\n";
        assert_eq!(render_footer(&view), expected);

        let json_val = render_json(&view);
        assert_eq!(
            json_val["sources"][0]["section_path"],
            "How to install the Windows Full-stack agent > Installation steps"
        );
    }

    #[test]
    fn claude_inference_renders_honest_footer_and_json() {
        let view = AnswerView {
            question: "How do alerts work?".to_owned(),
            mode: AnswerMode::Ask,
            body: "Configure alerts [1].".to_owned(),
            response_type: ResponseType::DocumentationGrounded,
            sources: Vec::new(),
            model: "claude-opus-5-5".to_owned(),
            inference: InferenceBackend::ClaudeCli,
        };
        let footer = render_footer(&view);
        assert!(footer.contains("AI inference: Claude Code (claude-opus-5-5)\n"));
        let json_val = render_json(&view);
        assert_eq!(json_val["inference"], "claude_cli");
        assert_eq!(json_val["model"], "claude-opus-5-5");
    }
}
