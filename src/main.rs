use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;

use s247::RunOutcome;
use s247::env::EnvSnapshot;
use s247::error::{AppError, write_app_error};
use s247::output::{OutputMode, is_broken_pipe, write_bytes};

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    let env = EnvSnapshot::capture();

    match s247::run(args, &env) {
        RunOutcome::Clap(err) => {
            let is_help_or_version = !err.use_stderr();
            match err.print() {
                Ok(()) => {
                    if is_help_or_version {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(2)
                    }
                }
                Err(io_err) if is_broken_pipe(&io_err) => ExitCode::SUCCESS,
                Err(io_err) => {
                    let _ = writeln!(io::stderr(), "error: {io_err}");
                    ExitCode::from(1)
                }
            }
        }
        RunOutcome::Success { stdout, mode } => {
            let mut out = io::stdout().lock();
            match write_bytes(&mut out, stdout.as_bytes()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(io_err) if is_broken_pipe(&io_err) => ExitCode::SUCCESS,
                Err(io_err) => {
                    drop(out);
                    report_app_error(AppError::Io(io_err), mode)
                }
            }
        }
        RunOutcome::Error { error, mode } => report_app_error(error, mode),
    }
}

fn report_app_error(error: AppError, mode: OutputMode) -> ExitCode {
    let code = error.exit_code();
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    match write_app_error(&error, mode, &mut out, &mut err) {
        Ok(()) => code,
        Err(io_err) if is_broken_pipe(&io_err) => ExitCode::SUCCESS,
        Err(io_err) => {
            drop(err);
            let _ = writeln!(io::stderr(), "error: {io_err}");
            ExitCode::from(1)
        }
    }
}
