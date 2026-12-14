use thiserror::Error;

use crate::types::FailureCode;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("permission denied: {0}")]
    Permission(String),

    #[error("audio error: {0}")]
    Audio(String),

    #[error("asr error: {0}")]
    Asr(String),

    #[error("refinement error: {0}")]
    Refine(String),

    #[error("injection error: {0}")]
    Inject(String),

    #[error("storage error: {0}")]
    Storage(String),

    #[error("invalid state transition: {0}")]
    InvalidState(String),

    #[error("operation timed out: {0}")]
    Timeout(String),
}

impl CoreError {
    pub fn failure_code(&self) -> FailureCode {
        match self {
            Self::Permission(_) => FailureCode::Permission,
            Self::Audio(_) => FailureCode::Audio,
            Self::Asr(_) | Self::Timeout(_) => FailureCode::Asr,
            Self::Inject(_) => FailureCode::Inject,
            Self::Refine(_) | Self::Storage(_) | Self::InvalidState(_) => FailureCode::Asr,
        }
    }
}
