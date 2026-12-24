//! Structured error types shared across CLI, GUI, and platform backends.
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    InvalidPath,
    InvalidUrl,
    RateLimited,
    Network,
    IntegrityMismatch,
    NotFound,
    AlreadyLocked,
    CorruptConfig,
    Cancelled,
    UnsupportedProfile,
    Io,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineError {
    pub code: ErrorCode,
    pub message: String,
    pub retry_after_secs: Option<u64>,
}

impl EngineError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retry_after_secs: None,
        }
    }

    pub fn rate_limited(status: u16, retry_after_secs: Option<u64>) -> Self {
        let message = match retry_after_secs {
            Some(secs) => format!("HTTP {status} rate limited (retry after {secs}s)"),
            None => format!("HTTP {status} rate limited"),
        };
        Self {
            code: ErrorCode::RateLimited,
            message,
            retry_after_secs,
        }
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for EngineError {}

impl From<std::io::Error> for EngineError {
    fn from(err: std::io::Error) -> Self {
        let code = match err.kind() {
            std::io::ErrorKind::NotFound => ErrorCode::NotFound,
            _ => ErrorCode::Io,
        };
        Self::new(code, err.to_string())
    }
}
