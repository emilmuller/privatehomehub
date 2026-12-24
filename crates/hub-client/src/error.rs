use std::sync::Arc;

use hub_protocol::{Problem, ProblemCode};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No answer. The hub may be off, or this device may be on another network.
    #[error("the hub cannot be reached")]
    Unreachable,
    /// Something answered, but it is not the hub this app knows.
    #[error("another computer answered instead of the hub")]
    NotTheHub,
    /// The username or password is wrong, or the hub is not the one it claims to be.
    #[error("wrong username or password")]
    WrongPassword,
    #[error("{0}")]
    Refused(Problem),
    /// A file on this device could not be read or written.
    #[error("{0}")]
    Disk(Arc<std::io::Error>),
    #[error("the hub and this app do not understand each other")]
    Protocol,
}

impl Error {
    /// The hub no longer accepts this device, so the user has to sign in again.
    pub fn is_signed_out(&self) -> bool {
        matches!(self, Self::Refused(problem) if problem.code == ProblemCode::SignedOut)
    }

    /// It is gone, or this user may not know that it is there.
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Refused(problem) if problem.code == ProblemCode::NotFound)
    }
}

impl From<Problem> for Error {
    fn from(problem: Problem) -> Self {
        match problem.code {
            ProblemCode::WrongPassword => Self::WrongPassword,
            _ => Self::Refused(problem),
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        // The reason sits somewhere inside a chain of wrapped errors.
        let mut source: Option<&(dyn std::error::Error + 'static)> = Some(&error);
        while let Some(inner) = source {
            if inner.to_string().contains("ApplicationVerificationFailure") {
                return Self::NotTheHub;
            }
            source = inner.source();
        }
        if error.is_decode() {
            tracing::warn!("Unexpected reply: {error}");
            return Self::Protocol;
        }
        tracing::debug!("Connection failed: {error:?}");
        Self::Unreachable
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Disk(Arc::new(error))
    }
}
