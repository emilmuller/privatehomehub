//! What in the wiki waits for people: questions that nobody has answered yet, and lines that say two different things.

use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    Audience,
    notices::{Notice, Thing, ThingKind, Weight},
    wiki::{WikiCard, WikiQuestion},
};

use crate::{Result, Wikis, page::Sight};

/// More than this are one pile.
const MOST: usize = 3;

fn notice(id: String, kind: &str, title: String, text: String, of: Audience, page: String) -> Notice {
    Notice {
        id,
        kind: kind.into(),
        icon: "📖".into(),
        title,
        text,
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: of != Audience::Home,
        about: Some(Thing::new(ThingKind::Wiki, page)),
        opens: None,
        presses: vec![],
    }
}

fn questions(all: Vec<WikiQuestion>) -> Vec<Notice> {
    if let Some(newest) = all.first().filter(|_| all.len() > MOST) {
        // If one of them is private, so is how many there are.
        let of = all.iter().map(|one| one.of).find(|of| *of != Audience::Home).unwrap_or(Audience::Home);
        let title = format!("{} questions in the wiki need an answer", all.len());
        return vec![notice(format!("questions-{}", newest.id), "question", title, String::new(), of, String::new())];
    }
    let one = |WikiQuestion { of, id, question, page, .. }: WikiQuestion| {
        let text = match page {
            Some(page) => format!("Your answer goes on the wiki page “{page}”"),
            None => "Your answer goes into the wiki".into(),
        };
        notice(format!("question-{id}"), "question", question, text, of, String::new())
    };
    all.into_iter().map(one).collect()
}

fn conflicts(cards: Vec<WikiCard>) -> Vec<Notice> {
    let open: Vec<WikiCard> = cards.into_iter().filter(|card| card.open > 0).collect();
    if open.len() > MOST {
        let of = open.iter().map(|card| card.of).find(|of| *of != Audience::Home).unwrap_or(Audience::Home);
        let title = format!("{} wiki pages have conflicting information", open.len());
        let id = format!("conflicts-{}", open.len());
        return vec![notice(id, "conflict", title, "Choose what's right on each of them".into(), of, String::new())];
    }
    let one = |WikiCard { of, id, name, open, .. }: WikiCard| {
        let title = format!("“{name}” has conflicting information");
        // It matters anew when another line comes up.
        let known = format!("conflict-{id}-{open}");
        notice(known, "conflict", title, "Choose what's right on the wiki page".into(), of, format!("{of}/{id}"))
    };
    open.into_iter().map(one).collect()
}

impl Wikis {
    async fn waiting(&self, asked: &Asked) -> Result<Vec<Notice>> {
        let (mut open, mut cards) = (Vec::new(), Vec::new());
        for wiki in self.all_of(asked.user, asked.person).await? {
            open.extend(wiki.questions(Sight::All).await?);
            cards.extend(wiki.cards(Sight::All).await?);
        }
        open.sort_by_key(|question| std::cmp::Reverse(question.at));
        let mut all = conflicts(cards);
        all.extend(questions(open));
        Ok(all)
    }
}

impl Lookout for Wikis {
    fn id(&self) -> &'static str {
        "wiki"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { self.waiting(asked).await.map_err(|error| error.to_string()) })
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use uuid::Uuid;

    use super::*;

    fn question(number: u128, of: Audience) -> WikiQuestion {
        let at = Timestamp::UNIX_EPOCH;
        WikiQuestion {
            of,
            id: Uuid::from_u128(number),
            question: format!("What is {number}?"),
            page: None,
            at,
            instruction: None,
        }
    }

    #[test]
    fn many_questions_are_one_notice() {
        let few = questions(vec![question(1, Audience::Home), question(2, Audience::Private)]);
        let shown: Vec<_> = few.iter().map(|notice| (notice.title.as_str(), notice.private)).collect();
        assert_eq!(shown, [("What is 1?", false), ("What is 2?", true)]);
        let many: Vec<_> = (1..=5).map(|number| question(number, Audience::Home)).collect();
        assert_eq!(questions(many)[0].title, "5 questions in the wiki need an answer");
    }
}
