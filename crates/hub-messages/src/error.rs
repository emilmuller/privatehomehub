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
    #[error("{0}")]
    BadRequest(&'static str),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Files(#[from] hub_blobs::Error),
    #[error(transparent)]
    Home(#[from] hub_home::HomeError),
    #[error(transparent)]
    Vault(#[from] hub_vault::VaultError),
}

impl From<MessagesError> for ApiError {
    fn from(error: MessagesError) -> Self {
        match error {
            MessagesError::NotFound => Self::not_found(),
            MessagesError::Conflict => Self::new(ProblemCode::Conflict, "The chat has changed in the meantime"),
            MessagesError::BadRequest(why) => Self::bad_request(why),
            other => Self::internal(other),
        }
    }
}
