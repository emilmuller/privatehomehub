//! What the AI has in mind at the beginning of every conversation, before it looks anything up.

use hub_protocol::wiki::{AppliesTo, WikiCard, WikiLine, WikiMemo};

use crate::{
    Result, Wiki,
    page::{Line, Sight},
    text::heading,
};

/// The size of all pages that are always in mind, in characters. More would make every conversation slower and dearer, and
/// the AI would not notice what matters.
const MOST: usize = 12_000;

/// So many memos that no page has yet.
const MOST_MEMOS: u32 = 60;

/// The order is always the same, so that nothing has to be told again that has not changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InMind {
    /// Pages in full.
    pub always: Vec<Open>,
    /// What was kept lately and is on no page yet, the first ones first.
    pub memos: Vec<WikiMemo>,
    /// The pages that it can look up.
    pub others: Vec<WikiCard>,
    /// Those with instructions, except for what applies to everything and for what it reads where it works anyway.
    pub instructions: Vec<WikiCard>,
    /// The skills that people have turned off, so that nobody writes them once more.
    pub off: Vec<WikiCard>,
    /// How many private pages and memos there are that do not belong into this conversation.
    pub hidden: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub card: WikiCard,
    /// Without footnotes, and without what somebody says who does not live here.
    pub text: String,
}

impl Wiki {
    pub async fn in_mind(&self, sight: Sight) -> Result<InMind> {
        let cards = self.cards(sight).await?;
        let mut mind = InMind::default();
        let mut size = 0;
        for card in cards {
            match &card.applies_to {
                Some(AppliesTo::WhenItFits | AppliesTo::WhenAsked) => {
                    mind.instructions.push(card);
                    continue;
                }
                Some(AppliesTo::Topic(topic)) => {
                    if !topic.comes_by_itself() {
                        mind.instructions.push(card);
                    }
                    continue;
                }
                Some(AppliesTo::Never) => {
                    mind.off.push(card);
                    continue;
                }
                Some(AppliesTo::Everything) => continue,
                None => {}
            }
            let text = if card.always { self.known_of(&card, sight).await? } else { String::new() };
            size += text.len();
            if card.always && size <= MOST {
                mind.always.push(Open { card, text });
            } else {
                mind.others.push(card);
            }
        }
        mind.memos = self.waiting_memos(sight, MOST_MEMOS).await?;
        mind.memos.retain(|memo| !memo.outside);
        if sight == Sight::Open {
            mind.hidden = self.hidden().await?;
        }
        Ok(mind)
    }

    /// The text of a page for somebody who cannot look at where it is known from. Whoever writes a letter to the family must
    /// not get a word into every conversation with that, so what rests on it is left out.
    async fn known_of(&self, card: &WikiCard, sight: Sight) -> Result<String> {
        let page = self.page(card.id, None, sight).await?;
        let now = self.lines_with_data(&page).await;
        let is_outside = |note: u32| page.sources.get(note as usize - 1).is_none_or(|source| source.outside);
        let lines = page.lines.iter().filter(|line| !line.sources.iter().any(|cite| is_outside(cite.source)));
        let text = |line: &WikiLine| now.get(&line.number).unwrap_or(&line.text).clone();
        Ok(joined(lines.map(|line| (text(line), line.gap, line.against.is_some()))))
    }

    /// How much there is that only private conversations see.
    async fn hidden(&self) -> Result<usize> {
        let hidden: i64 = sqlx::query_scalar(
            "select (select count(*) from sources where kind = 'memo' and private and deleted_at is null)
                  + (select count(distinct page) from lines where private and gone_in is null)",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(hidden as usize)
    }
}

/// Lines without footnotes, for the AI.
pub(crate) fn in_one_text(lines: &[Line]) -> String {
    joined(lines.iter().map(|line| (line.text.clone(), line.gap, line.against.is_some())))
}

/// Each line with whether there is an empty one before it, and whether another one says otherwise.
fn joined(lines: impl Iterator<Item = (String, bool, bool)>) -> String {
    let mut text = String::new();
    for (line, gap, is_open) in lines {
        if (gap || heading(&line).is_some()) && !text.is_empty() {
            text.push('\n');
        }
        text += &line;
        if is_open {
            text += " (another line says otherwise, and nobody has decided yet)";
        }
        text.push('\n');
    }
    text
}
