use crate::cli::UpdateArgs;
use crate::config::ConfigReport;
use crate::error::AppError;
use crate::output::OutputMode;

/// Runs a crawl of the Site24x7 help docs (`s247 update`).
pub fn run(report: &ConfigReport, args: &UpdateArgs, mode: OutputMode) -> Result<String, AppError> {
    let _ = (report, args, mode);
    Err(AppError::NotImplemented {
        command: "update",
        milestone: "M2",
    })
}
