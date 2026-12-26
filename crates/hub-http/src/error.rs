use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the request is not valid: {0}")]
    Request(String),
    #[error("nobody answers: {0}")]
    Unreachable(#[source] io::Error),
    #[error("the connection broke: {0}")]
    Broken(#[from] hyper::Error),
    #[error("the answer is not what was asked for: {0}")]
    Decode(String),
}

impl Error {
    /// There is an answer, but nobody can read it.
    pub fn is_decode(&self) -> bool {
        matches!(self, Self::Decode(_))
    }

    pub(crate) fn request(error: impl ToString) -> Self {
        Self::Request(error.to_string())
    }
}
