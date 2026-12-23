use std::time::Duration;

#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    /// The provider or the way to it has a problem that usually passes.
    #[error("the AI is not available right now: {message}")]
    Unavailable { message: String, retry_after: Option<Duration> },
    #[error("the conversation is too long for this model")]
    TooLong,
    #[error("the AI provider did not accept the key: {0}")]
    NotAllowed(String),
    /// Repeating the request would fail again.
    #[error("the AI provider did not accept the request: {0}")]
    Rejected(String),
    /// Nothing here says this. It is for whoever counts what the answers cost.
    #[error("this month's limit for the AI is used up")]
    LimitReached,
}

impl Error {
    pub(crate) fn unavailable(message: impl ToString) -> Self {
        Self::Unavailable { message: message.to_string(), retry_after: None }
    }

    /// Sorts an error reply. The wording is all there is to recognise a conversation that is too long.
    pub(crate) fn from_reply(status: u16, message: String, retry_after: Option<Duration>) -> Self {
        let message: String = message.chars().take(600).collect();
        match status {
            _ if says_too_long(&message) && !matches!(status, 429 | 500..) => Self::TooLong,
            413 => Self::TooLong,
            401..=403 => Self::NotAllowed(message),
            // OpenAI uses the status for "slow down" also when the account has run out of money.
            429 if message.contains("insufficient_quota") => Self::NotAllowed(message),
            0 | 408 | 409 | 425 | 429 | 500.. => Self::Unavailable { message, retry_after },
            _ => Self::Rejected(message),
        }
    }
}

/// Wordings of Claude, OpenAI, llama.cpp, Ollama, LM Studio, vLLM and OpenRouter.
fn says_too_long(message: &str) -> bool {
    let message = message.to_lowercase();
    [
        "prompt is too long",
        "prompt too long",
        "request_too_large",
        "context window",
        "context_length_exceeded",
        "maximum context length",
        "available context size",
        "greater than the context length",
        "exceed_context_size",
    ]
    .iter()
    .any(|wording| message.contains(wording))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_sorted_by_what_to_do_next() {
        let sort = |status, text: &str| Error::from_reply(status, text.into(), None);
        assert!(matches!(sort(400, "prompt is too long: 213462 tokens > 200000 maximum"), Error::TooLong));
        assert!(matches!(
            sort(400, "the request exceeds the available context size, try increasing it"),
            Error::TooLong
        ));
        assert!(matches!(sort(529, "Overloaded"), Error::Unavailable { .. }));
        assert!(matches!(sort(429, "insufficient_quota"), Error::NotAllowed(_)));
        assert!(matches!(sort(401, "invalid x-api-key"), Error::NotAllowed(_)));
        assert!(matches!(sort(400, "tools.0: bad schema"), Error::Rejected(_)));
    }
}
