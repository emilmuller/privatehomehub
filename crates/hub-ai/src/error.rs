use std::time::Duration;

#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    /// The provider or the way to it has a problem that usually passes.
    #[error("the AI isn't available right now: {message}")]
    Unavailable { message: String, retry_after: Option<Duration> },
    /// Nothing answers at the address of the provider, whichever model is asked.
    #[error("there is no response: {0}")]
    Unreachable(String),
    /// The account is empty, or its owner has set a limit with the provider that is reached.
    #[error("the account with the AI provider is out of credit: {0}")]
    NoCredit(String),
    #[error("the conversation is too long for this model")]
    TooLong,
    #[error("the AI provider rejected the API key: {0}")]
    NotAllowed(String),
    /// Repeating the request would fail again.
    #[error("the AI provider rejected the request: {0}")]
    Rejected(String),
    /// Nothing here says this. It is for whoever counts what the answers cost.
    #[error("this month's AI budget is used up")]
    LimitReached,
}

impl Error {
    /// What the provider said. Empty if there is nothing to add.
    pub fn said(&self) -> &str {
        match self {
            Self::Unavailable { message, .. }
            | Self::Unreachable(message)
            | Self::NoCredit(message)
            | Self::NotAllowed(message)
            | Self::Rejected(message) => message,
            Self::TooLong | Self::LimitReached => "",
        }
    }

    pub(crate) fn unavailable(message: impl ToString) -> Self {
        Self::Unavailable { message: message.to_string(), retry_after: None }
    }

    /// Sorts an error reply. The wording is all there is to recognise a conversation that is too long.
    pub(crate) fn from_reply(status: u16, message: String, retry_after: Option<Duration>) -> Self {
        let message: String = message.chars().take(600).collect();
        match status {
            _ if says_too_long(&message) && !matches!(status, 429 | 500..) => Self::TooLong,
            _ if status == 402 || (matches!(status, 0 | 400 | 403 | 429) && says_no_credit(&message)) => {
                Self::NoCredit(message)
            }
            413 => Self::TooLong,
            401 | 403 => Self::NotAllowed(message),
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
        "larger context length",
        "context length too small",
        "context length that is too small",
        "exceed_context_size",
    ]
    .iter()
    .any(|wording| message.contains(wording))
}

/// Several providers use the status for "slow down", or for a wrong request, also when the account has run out of money.
/// These are the codes of Claude and OpenAI, and the words of Claude and Gemini where they have no code for it.
fn says_no_credit(message: &str) -> bool {
    let message = message.to_lowercase();
    [
        "insufficient_quota",
        "credit_balance_exhausted",
        "spend_limit_exceeded",
        "usage_limit_exceeded",
        "billing_hard_limit_reached",
        "enforced_spend_limit_reached",
        "billing_error",
        "credit balance is too low",
        "specified api usage limits",
        "exceeded your current quota",
        "insufficient balance",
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
        for (status, text) in [
            (429, "You have no credits (insufficient_quota)"),
            (429, "Project limit (project_spend_limit_exceeded)"),
            (429, "Limit (enforced_spend_limit_reached)"),
            (400, "Your credit balance is too low to access the Anthropic API."),
            (402, "Insufficient Balance"),
        ] {
            assert!(matches!(sort(status, text), Error::NoCredit(_)), "{text}");
        }
        assert!(matches!(sort(429, "Rate limit reached for requests"), Error::Unavailable { .. }));
        assert!(matches!(sort(401, "invalid x-api-key"), Error::NotAllowed(_)));
        assert!(matches!(sort(400, "tools.0: bad schema"), Error::Rejected(_)));
    }
}
