use crate::env::EnvSnapshot;
use thiserror::Error;
use tracing_subscriber::EnvFilter;

/// Error building the log filter from `S247_LOG`.
#[derive(Debug, Error)]
#[error("invalid S247_LOG filter {value:?}: {source}")]
pub struct LogFilterError {
    pub value: String,
    #[source]
    pub source: tracing_subscriber::filter::ParseError,
}

/// Maps `-v` count and `-q` flag to the default `EnvFilter` directive string.
pub fn level_directive(verbose: u8, quiet: bool) -> &'static str {
    if quiet {
        return "error";
    }
    match verbose {
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    }
}

/// Builds the `EnvFilter`, letting a non-empty `S247_LOG` override `-v`/`-q`.
pub fn build_filter(
    verbose: u8,
    quiet: bool,
    env: &EnvSnapshot,
) -> Result<EnvFilter, LogFilterError> {
    if let Some(raw) = env.get("S247_LOG") {
        EnvFilter::try_new(raw).map_err(|source| LogFilterError {
            value: raw.to_owned(),
            source,
        })
    } else {
        Ok(EnvFilter::new(level_directive(verbose, quiet)))
    }
}

/// Initializes global `tracing` logging to stderr only.
///
/// Repeated initialization in test processes is ignored once a global subscriber is set.
pub fn init(verbose: u8, quiet: bool, env: &EnvSnapshot) -> Result<(), LogFilterError> {
    let filter = build_filter(verbose, quiet, env)?;
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{build_filter, level_directive};
    use crate::env::EnvSnapshot;

    #[test]
    fn verbosity_maps_to_expected_levels() {
        assert_eq!(level_directive(0, false), "warn");
        assert_eq!(level_directive(1, false), "info");
        assert_eq!(level_directive(2, false), "debug");
        assert_eq!(level_directive(3, false), "trace");
        assert_eq!(level_directive(5, false), "trace");
        assert_eq!(level_directive(0, true), "error");
        assert_eq!(level_directive(3, true), "error");
    }

    #[test]
    fn s247_log_overrides_verbosity_flags() {
        let env = EnvSnapshot::from_pairs([("S247_LOG", "s247=trace,warn")]);
        let filter = build_filter(0, true, &env).expect("valid filter");
        assert_eq!(filter.to_string(), "s247=trace,warn");
    }

    #[test]
    fn empty_s247_log_falls_back_to_flags() {
        let env = EnvSnapshot::from_pairs([("S247_LOG", "")]);
        let filter = build_filter(2, false, &env).expect("valid filter");
        assert_eq!(filter.to_string(), "debug");
    }

    #[test]
    fn invalid_s247_log_returns_error() {
        let env = EnvSnapshot::from_pairs([("S247_LOG", "s247=not_a_level[bad")]);
        let err = build_filter(0, false, &env).expect_err("invalid filter");
        assert!(err.to_string().contains("S247_LOG"));
    }
}
