// src/error.rs
//! Application error type (R-04): libraries return `Result` and never
//! panic with `unwrap`/`expect`/`panic!` outside tests.
//!
//! Display messages are ASCII-only (R-05). Wave 1 variants carry string
//! payloads so later waves (store, telemetry adapters) can add
//! source-carrying variants (e.g. rusqlite) without breaking callers.

use thiserror::Error;

/// Errors surfaced anywhere in the application (R-04).
#[derive(Debug, Error)]
pub enum AppError {
    /// Store (SQLite) failures: open, migration, query, write.
    #[error("store error: {0}")]
    Store(String),
    /// Telemetry source failures: parse, decode, source unavailable.
    #[error("telemetry error: {0}")]
    Telemetry(String),
    /// Domain computation failures: invalid input, infeasible strategy.
    #[error("domain error: {0}")]
    Domain(String),
    /// Configuration failures: load, parse, validation.
    #[error("config error: {0}")]
    Config(String),
    /// Underlying I/O failure (files, paths, permissions).
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl AppError {
    /// Builds an [`AppError::Store`] from any string-like payload.
    pub fn store(message: impl Into<String>) -> Self {
        AppError::Store(message.into())
    }

    /// Builds an [`AppError::Telemetry`] from any string-like payload.
    pub fn telemetry(message: impl Into<String>) -> Self {
        AppError::Telemetry(message.into())
    }

    /// Builds an [`AppError::Domain`] from any string-like payload.
    pub fn domain(message: impl Into<String>) -> Self {
        AppError::Domain(message.into())
    }

    /// Builds an [`AppError::Config`] from any string-like payload.
    pub fn config(message: impl Into<String>) -> Self {
        AppError::Config(message.into())
    }
}

/// Convenience alias used by every fallible public function (R-04).
pub type AppResult<T> = Result<T, AppError>;

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Display strings carry the layer prefix and stay ASCII (R-05).
    #[test]
    fn display_messages_are_prefixed_and_ascii() {
        let cases: [(AppError, &str); 4] = [
            (AppError::store("db is locked"), "store error: db is locked"),
            (
                AppError::telemetry("bad frame"),
                "telemetry error: bad frame",
            ),
            (AppError::domain("no solution"), "domain error: no solution"),
            (AppError::config("missing key"), "config error: missing key"),
        ];
        for (error, expected) in cases {
            let rendered = error.to_string();
            assert_eq!(rendered, expected);
            assert!(rendered.is_ascii(), "non-ASCII display: {rendered}");
        }
    }

    /// std::io::Error converts into the Io variant via `#[from]`.
    #[test]
    fn io_error_wraps_into_io_variant() {
        let io_error = std::io::Error::new(std::io::ErrorKind::NotFound, "missing file");
        let error = AppError::from(io_error);
        assert!(matches!(error, AppError::Io(_)));
        assert!(error.to_string().starts_with("io error: "));
    }

    /// `AppResult` composes with `?` over io errors (compile-level check).
    #[test]
    fn app_result_supports_question_mark_on_io() {
        fn read_len() -> AppResult<u64> {
            let metadata = std::fs::metadata("definitely-missing-file.tmp")?;
            Ok(metadata.len())
        }
        match read_len() {
            Err(AppError::Io(_)) => {}
            other => panic!("expected Io variant, got {other:?}"),
        }
    }
}
