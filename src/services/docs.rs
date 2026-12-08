use crate::cli::{DocsListArgs, DocsShowArgs};
use crate::config::ConfigReport;
use crate::error::AppError;
use crate::output::OutputMode;

/// Lists stored documents (`s247 docs list`).
pub fn list(
    report: &ConfigReport,
    args: &DocsListArgs,
    mode: OutputMode,
) -> Result<String, AppError> {
    let _ = (report, args, mode);
    Err(AppError::NotImplemented {
        command: "docs list",
        milestone: "M2",
    })
}

/// Shows one stored document (`s247 docs show <id>`).
pub fn show(
    report: &ConfigReport,
    args: &DocsShowArgs,
    mode: OutputMode,
) -> Result<String, AppError> {
    let _ = (report, args, mode);
    Err(AppError::NotImplemented {
        command: "docs show",
        milestone: "M2",
    })
}
