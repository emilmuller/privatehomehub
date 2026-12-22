use axum::{
    Json,
    extract::rejection::JsonRejection,
    http::{HeaderValue, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use hub_home::HomeError;
use hub_protocol::{NameError, Problem, ProblemCode};
use hub_vault::VaultError;

/// An error reply. Details of internal errors only go to the log.
#[derive(Debug)]
pub struct ApiError(pub Problem);

pub type Result<T> = std::result::Result<T, ApiError>;

impl ApiError {
    pub fn new(code: ProblemCode, title: impl Into<String>) -> Self {
        let status = match code {
            ProblemCode::WrongPassword | ProblemCode::SignedOut | ProblemCode::NewNonce => StatusCode::UNAUTHORIZED,
            ProblemCode::SlowDown => StatusCode::TOO_MANY_REQUESTS,
            ProblemCode::LinkNotValid => StatusCode::GONE,
            ProblemCode::UsernameTaken | ProblemCode::Conflict => StatusCode::CONFLICT,
            ProblemCode::NotAllowed => StatusCode::FORBIDDEN,
            ProblemCode::NotFound => StatusCode::NOT_FOUND,
            ProblemCode::BadRequest => StatusCode::BAD_REQUEST,
            ProblemCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self(Problem { status: status.as_u16(), code, title: title.into() })
    }

    pub fn bad_request(title: impl Into<String>) -> Self {
        Self::new(ProblemCode::BadRequest, title)
    }

    pub fn not_found() -> Self {
        Self::new(ProblemCode::NotFound, "Not found")
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!("{error}");
        Self::new(ProblemCode::Internal, "Something went wrong on the hub")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut response = (status, Json(self.0)).into_response();
        response.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/problem+json"));
        response
    }
}

impl From<VaultError> for ApiError {
    fn from(error: VaultError) -> Self {
        match error {
            VaultError::LinkNotValid => Self::new(ProblemCode::LinkNotValid, "This link is no longer valid"),
            VaultError::UsernameTaken => Self::new(ProblemCode::UsernameTaken, "This username is taken"),
            VaultError::NotFound => Self::not_found(),
            VaultError::Database(_) | VaultError::Migration(_) => Self::internal(error),
        }
    }
}

impl From<HomeError> for ApiError {
    fn from(error: HomeError) -> Self {
        match error {
            HomeError::NoSuchRestorePoint => Self::not_found(),
            HomeError::Database(_) | HomeError::Migration(_) => Self::internal(error),
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        Self::internal(error)
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        Self::internal(format!("{error:#}"))
    }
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
