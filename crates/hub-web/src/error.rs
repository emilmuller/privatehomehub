use axum::{
    Json,
    extract::rejection::JsonRejection,
    http::{HeaderValue, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use hub_home::HomeError;
use hub_protocol::{NameError, Problem, ProblemCode};
use hub_vault::VaultError;

use crate::Permission;

/// What a child hears.
const NEEDS_PERMISSION: &str = "You need permission for this. The people who manage your account have been asked.";
const NO_PERMISSION: &str = "The people who manage your account don't allow this";

/// An error reply. Details of internal errors only go to the log.
#[derive(Debug)]
pub struct ApiError {
    pub problem: Problem,
    /// What an app from elsewhere would have to be allowed.
    missing: Option<Permission>,
}

pub type Result<T> = std::result::Result<T, ApiError>;

impl ApiError {
    pub fn new(code: ProblemCode, title: impl Into<String>) -> Self {
        let status = match code {
            ProblemCode::WrongPassword
            | ProblemCode::NoCode
            | ProblemCode::NoPasskey
            | ProblemCode::SignedOut
            | ProblemCode::NewNonce => StatusCode::UNAUTHORIZED,
            ProblemCode::SlowDown => StatusCode::TOO_MANY_REQUESTS,
            ProblemCode::LinkNotValid => StatusCode::GONE,
            ProblemCode::UsernameTaken | ProblemCode::Conflict => StatusCode::CONFLICT,
            ProblemCode::NotAllowed | ProblemCode::NeedsPermission | ProblemCode::ConfirmFirst => StatusCode::FORBIDDEN,
            ProblemCode::NotFound => StatusCode::NOT_FOUND,
            ProblemCode::NotSupported => StatusCode::NOT_IMPLEMENTED,
            ProblemCode::Refused => StatusCode::UNPROCESSABLE_ENTITY,
            ProblemCode::Away => StatusCode::SERVICE_UNAVAILABLE,
            ProblemCode::BadRequest | ProblemCode::WrongKey => StatusCode::BAD_REQUEST,
            ProblemCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self { problem: Problem { status: status.as_u16(), code, title: title.into() }, missing: None }
    }

    pub fn bad_request(title: impl Into<String>) -> Self {
        Self::new(ProblemCode::BadRequest, title)
    }

    /// `words` are shown to people as they are.
    pub fn refused(words: impl Into<String>) -> Self {
        Self::new(ProblemCode::Refused, words)
    }

    pub fn not_found() -> Self {
        Self::new(ProblemCode::NotFound, "Not found")
    }

    /// For a request that this version of the hub does not know.
    pub fn not_supported() -> Self {
        Self::new(ProblemCode::NotSupported, "This hub doesn't support that")
    }

    /// An app from elsewhere was not allowed this by its person.
    pub fn app_may_not(missing: Permission) -> Self {
        let title = format!("This app doesn't have permission to do that. Its owner can allow it: {missing}");
        Self { missing: Some(missing), ..Self::new(ProblemCode::NotAllowed, title) }
    }

    /// The database refused to let somebody change what is not theirs. Not even that it is there is theirs to know. If this
    /// comes up without anybody trying, it is a mistake of the hub.
    fn not_theirs(error: &sqlx::Error) -> Self {
        tracing::warn!("Somebody tried to change what is not theirs: {error}");
        Self::not_found()
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!("{error}");
        Self::new(ProblemCode::Internal, "Something went wrong on the hub")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.problem.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut response = (status, Json(self.problem)).into_response();
        response.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/problem+json"));
        if let Some(missing) = self.missing {
            response.extensions_mut().insert(missing);
        }
        response
    }
}

impl From<VaultError> for ApiError {
    fn from(error: VaultError) -> Self {
        match error {
            VaultError::LinkNotValid => Self::new(ProblemCode::LinkNotValid, "This link is no longer valid"),
            VaultError::UsernameTaken => Self::new(ProblemCode::UsernameTaken, "This username is already taken"),
            VaultError::NotFound => Self::not_found(),
            VaultError::StaysOwner => Self::refused("A hub always has one owner, so this can't be changed"),
            VaultError::OnlyOwner => {
                Self::new(ProblemCode::NotAllowed, "Only the hub's owner can remove an administrator")
            }
            VaultError::Removed => {
                Self::refused("This account was removed. An administrator can restore it under “People”")
            }
            VaultError::RemovedJustNow => {
                Self::refused("An account can only be deleted permanently 30 days after it was removed")
            }
            VaultError::NeedsCarer => Self::refused("Someone has to manage a child account"),
            VaultError::StaysChild => Self::refused("A child account can't be an administrator"),
            VaultError::NeedsPermission => Self::new(ProblemCode::NeedsPermission, NEEDS_PERMISSION),
            VaultError::NoPermission => Self::new(ProblemCode::NeedsPermission, NO_PERMISSION),
            VaultError::Database(_) | VaultError::Migration(_) => Self::internal(error),
        }
    }
}

impl From<HomeError> for ApiError {
    fn from(error: HomeError) -> Self {
        match error {
            HomeError::NoSuchRestorePoint | HomeError::NoSuchCircle => Self::not_found(),
            HomeError::Circle(words) | HomeError::Stays(words) => Self::refused(words),
            HomeError::Database(error) => error.into(),
            HomeError::NoRoom | HomeError::Feature(_) | HomeError::Migration(_) => Self::internal(error),
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        if is_not_theirs(&error) { Self::not_theirs(&error) } else { Self::internal(error) }
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        match error.chain().filter_map(|cause| cause.downcast_ref()).find(|cause| is_not_theirs(cause)) {
            Some(cause) => Self::not_theirs(cause),
            None => Self::internal(format!("{error:#}")),
        }
    }
}

/// Whether the database refused this because of who it is for, see the row-level security in `hub_home`.
fn is_not_theirs(error: &sqlx::Error) -> bool {
    error.as_database_error().is_some_and(|error| error.code().as_deref() == Some("42501"))
}

impl From<NameError> for ApiError {
    fn from(error: NameError) -> Self {
        Self::bad_request(format!("The name {error}"))
    }
}

impl From<JsonRejection> for ApiError {
    fn from(error: JsonRejection) -> Self {
        Self::bad_request(error.body_text())
    }
}
