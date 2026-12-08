use crate::cli::IndexArgs;
use crate::config::ConfigReport;
use crate::error::AppError;
use crate::output::OutputMode;

/// Embeds stored chunks with the local embedding model (`s247 index`).
pub fn run(report: &ConfigReport, args: &IndexArgs, mode: OutputMode) -> Result<String, AppError> {
    let _ = (report, args, mode);
    Err(AppError::NotImplemented {
        command: "index",
        milestone: "M3",
    })
}
