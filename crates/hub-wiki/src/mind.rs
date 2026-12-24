//! What the AI has in mind at the beginning of every conversation, before it looks anything up.

use hub_protocol::wiki::{WikiCard, WikiMemo};

use crate::{Result, Wiki, page::Sight, text::heading};

/// The size of all pages that are always in mind, in characters. More would make every conversation slower and dearer, and
/// the AI would not notice what matters.
const MOST: usize = 24_000;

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
            let text = if card.always { self.told(&card, sight).await? } else { String::new() };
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
    async fn told(&self, card: &WikiCard, sight: Sight) -> Result<String> {
        let page = self.page(card.id, None, sight).await?;
        let is_outside = |note: u32| page.sources.get(note as usize - 1).is_none_or(|source| source.outside);
        let mut text = String::new();
        for line in page.lines.iter().filter(|line| !line.sources.iter().any(|cite| is_outside(cite.source))) {
            if (line.gap || heading(&line.text).is_some()) && !text.is_empty() {
                text.push('\n');
            }
            text += &line.text;
            if line.against.is_some() {
                text += " (another line says otherwise, and nobody has decided yet)";
            }
            text.push('\n');
        }
        Ok(text)
    }

    /// How much there is that only private conversations see.
    async fn hidden(&self) -> Result<usize> {
        let hidden: i64 = sqlx::query_scalar(
            "select (select count(*) from sources where kind = 'memo' and private)
                  + (select count(distinct page) from lines where private and gone_in is null)",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(hidden as usize)
    }
}
