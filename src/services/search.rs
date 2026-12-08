use crate::cli::SearchArgs;
use crate::config::ConfigReport;
use crate::error::AppError;
use crate::output::OutputMode;

/// Semantic search over embedded chunks (`s247 search`). Never calls the LLM.
pub fn run(report: &ConfigReport, args: &SearchArgs, mode: OutputMode) -> Result<String, AppError> {
    let _ = (report, args, mode);
    Err(AppError::NotImplemented {
        command: "search",
        milestone: "M3",
    })
}
