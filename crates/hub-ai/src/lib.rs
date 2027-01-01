//! One way to talk to every AI model.
//!
//! A [`Model`] knows where it runs and which protocol it speaks. [`Client::reply`] sends it a conversation and reports
//! the answer piece by piece. Dropping the future interrupts the model, which works the same with every provider.
//!
//! Nothing here knows about people, databases or tools that do things. That is the job of `hub-agent`.

mod ability;
mod chat;
mod claude;
mod embed;
mod error;
mod form;
mod http;
mod lm_studio;
mod lookup;
mod ollama;
mod price;
mod rerank;
mod responses;
mod types;
mod wants;

pub use ability::{ability, better};
pub use error::Error;
pub use form::{Filled, Unfilled, fill_in, left_out};
pub use lookup::{Cite, Lookup, LookupKind, Page};
pub use price::{Price, cost};
pub use types::*;

pub type Result<T> = std::result::Result<T, Error>;

/// Sends requests to models. Cheap to clone.
#[derive(Clone, Default)]
pub struct Client {
    http: http::Http,
}

impl Client {
    /// Asks the model for the next message of a conversation. `on_piece` sees the answer while it is written.
    ///
    /// Failed requests are not repeated here, because only the caller knows how long it may wait.
    pub async fn reply(
        &self,
        model: &Model,
        request: &Request<'_>,
        on_piece: impl FnMut(Piece) + Send,
    ) -> Result<Reply> {
        match model.endpoint.protocol {
            Protocol::Claude => claude::reply(model, request, on_piece).await,
            Protocol::OpenAi => responses::reply(&self.http, model, request, on_piece).await,
            Protocol::OpenAiChat => chat::reply(&self.http, model, request, on_piece).await,
        }
    }

    /// Turns texts into vectors, in the same order.
    pub async fn embed(&self, endpoint: &Endpoint, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        embed::embed(&self.http, endpoint, model, texts).await
    }

    /// How well each of these texts answers the question. A larger number is better. The numbers of one model say nothing
    /// about those of another.
    pub async fn rerank(&self, endpoint: &Endpoint, model: &str, question: &str, texts: &[String]) -> Result<Vec<f32>> {
        rerank::rerank(&self.http, endpoint, model, question, texts).await
    }

    /// The names of the models an endpoint offers.
    pub async fn models(&self, endpoint: &Endpoint) -> Result<Vec<OfferedModel>> {
        match endpoint.protocol {
            Protocol::Claude => claude::models(endpoint).await,
            Protocol::OpenAi | Protocol::OpenAiChat => embed::models(&self.http, endpoint).await,
        }
    }
}
