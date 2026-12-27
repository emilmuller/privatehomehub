use std::borrow::Cow;

use hub_homes::HomesError;
use hub_protocol::ProblemCode;
use hub_web::ApiError;

pub type Result<T, E = MessagesError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum MessagesError {
    /// Also used for chats that exist but are none of this person's business.
    #[error("not found")]
    NotFound,
    /// The letter does not fit what the chat is like by now.
    #[error("the chat has changed")]
    Conflict,
    /// Another home has to answer first, and its hub is not there.
    #[error("the other home is away")]
    Away,
    /// The hub of the other home is older, or somebody's own version, and cannot do this.
    #[error("the other home does not support this")]
    NotSupported,
    #[error("{0}")]
    BadRequest(Cow<'static, str>),
    #[error(transparent)]
    Homes(HomesError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Files(#[from] hub_blobs::Error),
    #[error(transparent)]
    Home(#[from] hub_home::HomeError),
    #[error(transparent)]
    Vault(#[from] hub_vault::VaultError),
}

impl MessagesError {
    pub fn bad(why: &'static str) -> Self {
        Self::BadRequest(why.into())
    }
}

/// What the hub that keeps a chat says is what the app would have heard from it.
impl From<HomesError> for MessagesError {
    fn from(error: HomesError) -> Self {
        match error {
            error if error.is_away() => Self::Away,
            // Not connected any more, or not yet.
            HomesError::NotFound => Self::NotFound,
            HomesError::NotSupported => Self::NotSupported,
            HomesError::Answered(problem) => match problem.code {
                ProblemCode::NotFound => Self::NotFound,
                ProblemCode::Conflict => Self::Conflict,
                ProblemCode::Away => Self::Away,
                ProblemCode::BadRequest => Self::BadRequest(problem.title.into()),
                _ => Self::Homes(HomesError::Answered(problem)),
            },
            error => Self::Homes(error),
        }
    }
}

/// What stops this home from learning what is new in another one.
impl From<MessagesError> for HomesError {
    fn from(error: MessagesError) -> Self {
        match error {
            MessagesError::Homes(error) => error,
            MessagesError::NotFound => Self::NotFound,
            MessagesError::NotSupported => Self::NotSupported,
            other => Self::Thing(other.into()),
        }
    }
}

impl From<MessagesError> for ApiError {
    fn from(error: MessagesError) -> Self {
        match error {
            MessagesError::NotFound => Self::not_found(),
            MessagesError::Conflict => Self::new(ProblemCode::Conflict, "The chat has changed in the meantime"),
            MessagesError::Away => Self::new(ProblemCode::Away, "The hub of the other home isn't responding"),
            MessagesError::NotSupported => {
                Self::new(ProblemCode::NotSupported, "The other home's hub doesn't support this")
            }
            MessagesError::BadRequest(why) => Self::bad_request(why),
            MessagesError::Vault(error) => error.into(),
            other => Self::internal(other),
        }
    }
}
