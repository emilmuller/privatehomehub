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
    /// Not the code that was chosen on this device.
    #[error("wrong code, {left} tries left")]
    WrongCode { left: u8 },
    /// No code gets in here, or not any more after too many wrong ones. The password does.
    #[error("only the password gets in")]
    NoCode,
    /// The hub does not know this passkey, or it does not open what is encrypted for this person.
    #[error("the hub does not know this passkey")]
    NoPasskey,
    /// Whatever keeps the passkeys did not answer.
    #[error("{0}")]
    Passkey(#[from] hub_passkey::Error),
    #[error("{0}")]
    Refused(Problem),
    /// A file on this device could not be read or written.
    #[error("{0}")]
    Disk(Arc<std::io::Error>),
    #[error("the hub and this app do not understand each other")]
    Protocol,
    /// The new version that the hub has for this app cannot be used.
    #[error("{0}")]
    NewVersion(Arc<hub_release::Error>),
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

    /// Somebody else was quicker, so what this was about is not like that any more.
    pub fn is_conflict(&self) -> bool {
        matches!(self, Self::Refused(problem) if problem.code == ProblemCode::Conflict)
    }
}

impl From<Problem> for Error {
    fn from(problem: Problem) -> Self {
        match problem.code {
            ProblemCode::WrongPassword => Self::WrongPassword,
            ProblemCode::NoCode => Self::NoCode,
            ProblemCode::NoPasskey => Self::NoPasskey,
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

impl From<hub_messenger::pieces::Damaged> for Error {
    fn from(_: hub_messenger::pieces::Damaged) -> Self {
        Self::Protocol
    }
}

impl From<hub_release::Error> for Error {
    fn from(error: hub_release::Error) -> Self {
        match error {
            hub_release::Error::Disk(error) => error.into(),
            hub_release::Error::Web(error) => error.into(),
            other => Self::NewVersion(Arc::new(other)),
        }
    }
}
