use hub_protocol::{NameError, ProblemCode};
use hub_web::ApiError;

pub type Result<T, E = FilesError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum FilesError {
    /// Also used for things that exist but are somebody else's business.
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    NotAllowed(&'static str),
    #[error("{0}")]
    BadRequest(String),
    /// It is not what the person saw any more, so what they did to it might destroy what somebody else did.
    #[error("someone else changed it in the meantime")]
    Conflict,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Storage(#[from] hub_blobs::Error),
    #[error(transparent)]
    Homes(#[from] hub_homes::HomesError),
    #[error(transparent)]
    Talk(#[from] hub_talk::TalkError),
    #[error(transparent)]
    Home(#[from] hub_home::HomeError),
    #[error(transparent)]
    Contacts(hub_contacts::ContactsError),
    #[error(transparent)]
    Vision(#[from] hub_vision::VisionError),
    #[error(transparent)]
    Reading(#[from] hub_reader::ReadError),
    #[error(transparent)]
    Hearing(#[from] hub_hearing::HearingError),
    #[error(transparent)]
    Vault(#[from] hub_vault::VaultError),
    #[error(transparent)]
    Crashed(#[from] tokio::task::JoinError),
    #[error(transparent)]
    Picture(#[from] image::ImageError),
}

impl FilesError {
    /// It may still come back from a backup.
    pub(crate) fn is_missing(&self) -> bool {
        matches!(self, Self::Storage(hub_blobs::Error::NotFound(_)))
    }
}

impl From<NameError> for FilesError {
    fn from(error: NameError) -> Self {
        Self::BadRequest(format!("The name {error}"))
    }
}

/// A contact that somebody cannot see is as good as none.
impl From<hub_contacts::ContactsError> for FilesError {
    fn from(error: hub_contacts::ContactsError) -> Self {
        match error {
            hub_contacts::ContactsError::NotFound => Self::NotFound,
            error => Self::Contacts(error),
        }
    }
}

impl From<FilesError> for ApiError {
    fn from(error: FilesError) -> Self {
        use hub_blobs::Error as Storage;
        match error {
            FilesError::NotFound => Self::not_found(),
            FilesError::NotAllowed(why) => Self::new(ProblemCode::NotAllowed, why),
            FilesError::Conflict => Self::new(ProblemCode::Conflict, "Someone else changed it in the meantime"),
            FilesError::BadRequest(why) => Self::bad_request(why),
            FilesError::Storage(Storage::NotFound(_)) => Self::refused(
                "The hub can't find this file right now. If it was just restored from a backup, try again later.",
            ),
            FilesError::Homes(error) => error.into(),
            FilesError::Talk(error) => error.into(),
            FilesError::Contacts(error) => error.into(),
            FilesError::Storage(error @ (Storage::Mismatch { .. } | Storage::WrongOffset { .. })) => {
                Self::bad_request(error.to_string())
            }
            other => Self::internal(other),
        }
    }
}
