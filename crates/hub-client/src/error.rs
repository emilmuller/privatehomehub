use std::sync::Arc;

use hub_protocol::{Problem, ProblemCode};
use hub_words::capital;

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
    /// This device keeps none for the person who wants to come in, and they did not use one from another device.
    #[error("there is no passkey for this person here")]
    NoPasskeyHere,
    /// They have to show that it is still them, with [`Session::confirm`](crate::Session::confirm), and then try again.
    #[error("somebody else may have found this device open")]
    ConfirmFirst,
    /// There is a typing mistake in the recovery code, or it is something else.
    #[error("this is not a recovery code")]
    NotARecoveryCode,
    /// It is one, but it opens nothing (any more).
    #[error("this recovery code is not valid")]
    RecoveryCodeNotValid,
    /// Whoever is to be a recovery contact has no keys yet, because they have not used the app.
    #[error("this person was never in the app")]
    NeverInApp,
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
    #[cfg(not(target_family = "wasm"))]
    NewVersion(Arc<hub_release::Error>),
}

const CONFIRM_FIRST: &str = "Confirm that it's you with your password or a passkey first.";
/// The hub cannot say which of the two it is.
const NO_PASSKEY: &str = "This passkey isn't for this home, or it was removed. Enter your password instead.";

impl Error {
    /// The same for whoever has typed a recovery code and knows nothing of the link that it stands for.
    pub(crate) fn about_code(self) -> Self {
        match self {
            Self::Refused(problem) if problem.code == ProblemCode::LinkNotValid => Self::RecoveryCodeNotValid,
            other => other,
        }
    }

    /// What it means for people, and what they can do about it.
    pub fn explain(&self) -> String {
        match self {
            Error::Unreachable => {
                "Can't connect to your hub. Check that it's turned on and that this device is online. If you're not at \
                 home, an administrator has to turn on remote access."
            }
            Error::NotTheHub => {
                "Blocked: this isn't the hub you signed in to. If someone reinstalled the hub, ask them for a new link."
            }
            Error::WrongPassword => "Wrong username or password. Try again.",
            Error::NoCode => "Enter your password.",
            Error::WrongCode { left: 0 } => "Enter your password. After that, you can use your PIN again.",
            Error::WrongCode { left: 1 } => "Wrong PIN. 1 try left.",
            Error::WrongCode { left } => return format!("Wrong PIN. {left} tries left."),
            Error::NoPasskey => NO_PASSKEY,
            Error::NoPasskeyHere => {
                "There's no passkey for your account on this device. Enter your password, or use a passkey on your phone \
                 or a security key."
            }
            Error::ConfirmFirst => CONFIRM_FIRST,
            Error::NeverInApp => "They have to open the app first. Try again after that.",
            Error::NotARecoveryCode => "This isn't a recovery code. Check it for typos.",
            Error::RecoveryCodeNotValid => {
                "This recovery code doesn't work. It was already used, denied or replaced by a newer one."
            }
            Error::Passkey(trouble) => match trouble {
                hub_passkey::Error::Cancelled => "The passkey wasn't used. Try again.",
                hub_passkey::Error::AlreadyThere => "This device already has a passkey for your account.",
                hub_passkey::Error::NoSecret if cfg!(windows) => {
                    "This passkey can't unlock your encrypted data. Install the latest Windows updates, or use a phone or \
                     a security key."
                }
                hub_passkey::Error::NoSecret => "This passkey can't unlock your encrypted data. Use another device.",
                hub_passkey::Error::Failed(_) => "Couldn't use the passkey. Try again.",
            },
            Error::Disk(_) => "Couldn't read or save a file on this device. Check that there's enough free space.",
            #[cfg(not(target_family = "wasm"))]
            Error::NewVersion(_) => "The app update was damaged and wasn't installed. Your hub will try again later.",
            Error::Protocol => "The app and the hub have incompatible versions. Update both and try again.",
            Error::Refused(problem) => match problem.code {
                ProblemCode::WrongPassword => "Wrong username or password. Try again.",
                ProblemCode::NoCode => "Enter your password.",
                ProblemCode::NoPasskey => NO_PASSKEY,
                ProblemCode::ConfirmFirst => CONFIRM_FIRST,
                ProblemCode::SlowDown => "Too many attempts. Wait a minute and try again.",
                ProblemCode::LinkNotValid => "This link has expired or was already used. Ask for a new one.",
                ProblemCode::UsernameTaken => "This username is taken. Choose another one.",
                ProblemCode::SignedOut => "You've been signed out on this device. Sign in again.",
                // The hub says why, in words for people.
                ProblemCode::NotAllowed
                | ProblemCode::NeedsPermission
                | ProblemCode::BadRequest
                | ProblemCode::WrongKey
                | ProblemCode::NotSupported => {
                    let why = capital(problem.title.trim_end_matches('.'));
                    return format!("{why}.");
                }
                ProblemCode::Conflict => "Someone else changed this at the same time. Check it and try again.",
                ProblemCode::NotFound => "This no longer exists.",
                ProblemCode::Refused => return problem.title.clone(),
                ProblemCode::Away => "The other home isn't available right now. Try again later.",
                ProblemCode::NewNonce | ProblemCode::Internal => "Something went wrong on your hub. Try again.",
            },
        }
        .into()
    }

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
            ProblemCode::ConfirmFirst => Self::ConfirmFirst,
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

#[cfg(not(target_family = "wasm"))]
impl From<hub_release::Error> for Error {
    fn from(error: hub_release::Error) -> Self {
        match error {
            hub_release::Error::Disk(error) => error.into(),
            hub_release::Error::Web(error) => error.into(),
            other => Self::NewVersion(Arc::new(other)),
        }
    }
}
