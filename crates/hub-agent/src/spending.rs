//! What the AI costs, for everybody at home together, and the limit that the owner sets.
//!
//! Every request to a model goes through [`Spending::reply`], so that nothing can be spent that is not counted. The
//! amounts are worked out from the tokens, because providers do not say what an answer cost.

use std::{
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use hub_ai::{Client, Error, Message, Model, Piece, Reply, Request, ToolDefinition, Usage, cost};
use hub_protocol::ai::{AiSpending, AiUse};
use hub_safe::write_file;
use jiff::ZonedDateTime;

use crate::{account::lock, context, minutes};

pub struct Spending {
    client: Client,
    /// Next to the settings, so that it is there as long as the keys are.
    file: PathBuf,
    now: Mutex<AiSpending>,
}

impl Spending {
    pub fn open(file: PathBuf) -> Self {
        // Without the file, which is the case in the first month, everything begins at zero.
        let now = std::fs::read(&file).ok().and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default();
        Self { client: Client::default(), file, now: Mutex::new(now) }
    }

    /// For everything that costs nothing or next to nothing.
    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn this_month(&self) -> AiSpending {
        let mut now = lock(&self.now);
        begin_month(&mut now);
        now.clone()
    }

    /// Whether there is anything left of the limit. An answer that has begun is finished, so a little more than the
    /// limit can be spent.
    pub fn has_room(&self, model: &Model, limit: Option<u32>) -> bool {
        // What costs nothing goes on.
        let is_free = hub_ai::Price::of(model).is_none();
        is_free || limit.is_none_or(|limit| self.this_month().dollars < f64::from(limit))
    }

    /// Asks a model, and counts what it costs, also when nobody waits for the end of the answer.
    pub async fn reply(
        &self,
        limit: Option<u32>,
        model: &Model,
        request: &Request<'_>,
        mut on_piece: impl FnMut(Piece) + Send,
    ) -> hub_ai::Result<Reply> {
        if !self.has_room(model, limit) {
            return Err(Error::LimitReached);
        }
        let mut open = Open::of(self, model, request);
        let mut has_begun = false;
        let reply = self
            .client
            .reply(model, request, |piece| {
                if !has_begun {
                    has_begun = true;
                    open.usage = asked(request);
                }
                if matches!(piece, Piece::Text(_) | Piece::Call(_) | Piece::Input(_)) {
                    open.bits += 1;
                    open.first_word.get_or_insert_with(|| open.began.elapsed());
                }
                if let Piece::Thinking(text) | Piece::Text(text) | Piece::Input(text) = &piece {
                    open.usage.output += context::tokens(text) as u64;
                }
                on_piece(piece);
            })
            .await;
        open.has_ended = true;
        if let Ok(reply) = &reply
            && reply.usage != Usage::default()
        {
            open.usage = reply.usage;
        }
        reply
    }

    fn add(&self, model: &Model, job: &str, usage: Usage) {
        let dollars = cost(model, usage);
        if dollars <= 0. {
            return;
        }
        let mut now = lock(&self.now);
        begin_month(&mut now);
        now.dollars += dollars;
        *now.models.entry(model.name.clone()).or_default() += dollars;
        *now.uses.entry(what_for(job)).or_default() += dollars;
        let written =
            serde_json::to_vec_pretty(&*now).map_err(Into::into).and_then(|json| write_file(&self.file, &json));
        if let Err(error) = written {
            tracing::error!("What the AI costs could not be written down: {error}");
        }
    }
}

/// An answer that is being written. Counts when it ends, however that happens.
struct Open<'a> {
    spending: &'a Spending,
    model: &'a Model,
    request: &'a Request<'a>,
    usage: Usage,
    began: Instant,
    first_word: Option<Duration>,
    /// How many bits it came in. Few for a long answer mean that people do not see it grow.
    bits: usize,
    /// Not if nobody waited for the end, and then the usage is only what can be known without the provider.
    has_ended: bool,
}

impl<'a> Open<'a> {
    fn of(spending: &'a Spending, model: &'a Model, request: &'a Request<'a>) -> Self {
        let (began, usage) = (Instant::now(), Usage::default());
        Self { spending, model, request, usage, began, first_word: None, bits: 0, has_ended: false }
    }
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        let Self { spending, model, request, usage, .. } = *self;
        spending.add(model, request.job, usage);
        // Where time and money go. Never what it was about.
        tracing::info!(
            job = request.job,
            model = model.name,
            tools = request.tools.len(),
            messages = request.messages.len(),
            // In characters, to see what the tokens go to. What is missing are the provider's own tools.
            instructions = request.system.len(),
            tools_size = request.known_tools().map(ToolDefinition::size).sum::<usize>(),
            messages_size = request.messages.iter().map(|message| 3 * context::message_tokens(message)).sum::<usize>(),
            read = usage.input,
            remembered = usage.cached,
            written = usage.output,
            searches = usage.searches,
            cents = format_args!("{:.2}", cost(model, usage) * 100.),
            first_word_ms = self.first_word.map(|time| time.as_millis() as u64),
            bits = self.bits,
            all_ms = self.began.elapsed().as_millis() as u64,
            has_ended = self.has_ended,
            "Asked a model"
        );
    }
}

/// What people have from a [job](Request::job).
pub fn what_for(job: &str) -> AiUse {
    match job {
        "answer" | "helper" | "search" | "notes" | "the same question about many things" => AiUse::Assistant,
        "coding" => AiUse::Coding,
        "chat" | "whether to speak" | "whether it is a yes" => AiUse::Messages,
        "task" | "whether it waits for this" => AiUse::Tasks,
        "idea" | "search for an idea" | "whether there is something to do" => AiUse::Suggestions,
        "tidying" | minutes::WORTH_KEEPING | "whether it was said" => AiUse::Wiki,
        "part of the hub" | "few words" | "whether an email says too much" => AiUse::Reading,
        "title" | "whether they want to share it" | "whether a step needs a yes" => AiUse::Small,
        _ => AiUse::Other,
    }
}

/// What the model reads for this request, as far as it can be known before the end. Once it has answered in a conversation,
/// the provider remembers everything but the last message.
pub fn asked(request: &Request<'_>) -> Usage {
    let messages: Vec<u64> = request.messages.iter().map(|message| context::message_tokens(message) as u64).collect();
    let tools = request.known_tools().map(|tool| tool.size() / 3).sum::<usize>();
    let input = (context::tokens(request.system) + tools) as u64 + messages.iter().sum::<u64>();
    let goes_on = request.messages.iter().any(|message| matches!(message, Message::Assistant(_)));
    let cached = if goes_on { input - messages.last().copied().unwrap_or(input) } else { 0 };
    Usage { input, cached, ..Usage::default() }
}

fn begin_month(now: &mut AiSpending) {
    let month = ZonedDateTime::now().strftime("%Y-%m").to_string();
    if now.month != month {
        *now = AiSpending { month, ..AiSpending::default() };
    }
}
