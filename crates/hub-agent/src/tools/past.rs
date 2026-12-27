//! What was said in an earlier conversation, or in this one before it was summarised.

use hub_files::TextPage;
use jiff::tz::TimeZone;
use uuid::Uuid;

use super::{
    Failure, Job, Work,
    memory::{self, Remember},
    open::{Asked, Opened},
    reading, title,
};
use crate::{
    books::{Body, text_of},
    clock,
};

/// Without this, reading an old conversation would bring back what people deleted on purpose.
const REMOVED: &str = "\n[This was removed since. Do not remember it again on your own.]";

/// A conversation, page by page. The page with the newest messages comes first.
pub(super) async fn read(work: &Work, id: Uuid, asked: &Asked<'_>, zone: &TimeZone) -> Result<Option<Opened>, Failure> {
    let books = &work.account.books;
    let Some(talk) = books.talk(id).await? else { return Ok(None) };
    if !talk.secrecy.is_open() && work.is_tidying() && !work.is_private() {
        return Err(Failure("That conversation is private and has its own turn".into()));
    }
    if !work.talk.shown.id.is_nil() {
        books.knows_from(work.talk.shown.id, id).await?;
    }
    let room = asked.room();
    let mut pages = vec![String::new()];
    for entry in books.path(talk.head).await?.iter().rev() {
        let text = match &entry.body {
            Body::Person { content, .. } => format!("Person: {}", text_of(content)),
            Body::Notice { text, .. } => format!("Hub: {text}"),
            Body::Ai { reply, .. } => {
                let calls = reply.calls().map(|call| format!("\n[{}]", title(&call.name, &call.input)));
                format!("You: {}{}", reply.text(), calls.collect::<String>())
            }
            Body::Result { name, output, .. } => {
                let note = match memory::remembered(output).filter(|_| name == Remember::NAME) {
                    Some(memo) if work.account.memo(memo).await?.is_none() => REMOVED,
                    _ => "",
                };
                format!("Result of {name}: {}{note}", super::cut(output, 1000))
            }
            Body::Setup { .. } | Body::Background { .. } | Body::Summary { .. } | Body::Pause { .. } => continue,
        };
        let text = format!("{}\n{text}\n\n", clock::written(entry.created_at, zone));
        match pages.last_mut().filter(|page| page.is_empty() || page.len() + text.len() < room) {
            Some(page) => page.insert_str(0, &text),
            None => pages.push(text),
        }
    }
    let count = pages.len();
    let pages: Vec<TextPage> =
        (1..).zip(pages).map(|(page, text)| TextPage { page, name: None, text, seen: false }).collect();
    let text = if asked.find.is_some() || asked.line.is_some() {
        reading::shown(&pages, asked, room)
    } else {
        let number = asked.page.unwrap_or(1).max(1);
        let page = pages.get(number as usize - 1);
        let page = page.ok_or_else(|| Failure(format!("There are only {count} pages")))?;
        let older = if number as usize == count { "" } else { ". The next one is older" };
        format!("[Page {number} of {count}{older}]\n\n{}", page.text)
    };
    let name = &talk.shown.title;
    let is_another = talk.shown.id != work.talk.shown.id && !work.is_tidying();
    let secrecy = talk.secrecy.and(is_another.into());
    let opened = Opened::new(format!("# “{name}” (conversation, id {id})\n{text}"), secrecy);
    Ok(Some(opened.titled("Reading an earlier conversation", name)))
}
