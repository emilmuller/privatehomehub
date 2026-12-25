use std::{collections::HashMap, path::Path};

use data_encoding::BASE64;
use hub_client::{
    Error,
    protocol::{
        Audience,
        ai::{AiPart, Content, Conversation, EntryBody},
        calendar::CalendarContent,
    },
};
use jiff::{Timestamp, tz::TimeZone};

use crate::{Export, Part, names::Names};

impl Export<'_> {
    /// Those that the hub keeps. The others come from somewhere else, or are only a view on something.
    pub async fn calendars(&mut self, to: &Path) -> Result<(), Error> {
        let mut calendars = self.session.calendars().await?;
        calendars.retain(|calendar| {
            matches!(calendar.details.content, CalendarContent::Events | CalendarContent::Connected { .. })
                && (calendar.audience != Audience::Home || self.wanted.shared)
        });
        let mut names = Names::default();
        for (done, calendar) in calendars.iter().enumerate() {
            self.tell(Part::Calendars, done, calendars.len());
            let file = self.session.export_events(calendar.id).await?;
            self.write(to.join(names.file(&format!("{}.ics", calendar.details.name))), file).await?;
        }
        Ok(())
    }

    /// A file for each part, because only one of them is for everyone.
    pub async fn contacts(&mut self, to: &Path) -> Result<(), Error> {
        for (of, top) in self.tops().await? {
            let file = self.session.export_contacts(of).await?;
            if !file.is_empty() {
                self.write(to.join(format!("{top}.vcf")), file).await?;
            }
        }
        Ok(())
    }

    /// Whose things are wanted, and what Explorer calls the folder with those files.
    async fn tops(&self) -> Result<Vec<(Audience, String)>, Error> {
        let spaces = self.session.tree(None).await?.spaces.into_iter().map(|top| (top.space, top.name));
        Ok(spaces.filter(|(of, _)| *of != Audience::Home || self.wanted.shared).collect())
    }

    /// Every page as Markdown.
    pub async fn wiki(&mut self, to: &Path) -> Result<(), Error> {
        let mut cards = self.session.wiki().await?;
        cards.retain(|card| card.of != Audience::Home || self.wanted.shared);
        let tops = self.tops().await?;
        let mut folders = HashMap::<_, Names>::new();
        for (done, card) in cards.iter().enumerate() {
            self.tell(Part::Wiki, done, cards.len());
            let page = self.session.wiki_page(card.of, card.id).await?;
            let top = tops.iter().find(|(of, _)| *of == card.of).map_or("Private", |(_, top)| top);
            let mut folder = to.join(top);
            // Such as `House/Kitchen`.
            for part in card.folder.split('/').filter(|part| !part.is_empty()) {
                folder.push(Names::default().folder(part));
            }
            let name = folders.entry(folder.clone()).or_default().file(&format!("{}.md", card.name));
            self.write(folder.join(name), format!("# {}\n\n{}\n", card.name, page.text.trim())).await?;
        }
        Ok(())
    }

    /// What the assistant noted down for the pages of the wiki.
    pub async fn memos(&mut self, to: &Path) -> Result<(), Error> {
        for (of, top) in &self.tops().await? {
            let mut lines = String::new();
            let mut skip = 0;
            loop {
                let memos = self.session.wiki_memos(*of, skip).await?;
                if memos.is_empty() {
                    break;
                }
                skip += memos.len() as u32;
                memos
                    .iter()
                    .for_each(|memo| lines.push_str(&format!("- {}: {}\n", day(memo.at), one_line(&memo.text))));
            }
            if !lines.is_empty() {
                self.write(to.join(top).join("Notes of the assistant.md"), lines).await?;
            }
        }
        Ok(())
    }

    /// What was said, without the steps in between.
    pub async fn assistant(&mut self, to: &Path) -> Result<(), Error> {
        let mut conversations = self.session.ai().conversations().await?;
        // A helper reports to the conversation it works for.
        conversations.retain(|conversation| conversation.parent.is_none());
        let name = self.session.assistant().await?.name;
        let mut names = Names::default();
        for (done, conversation) in conversations.iter().enumerate() {
            self.tell(Part::Assistant, done, conversations.len());
            self.conversation(to, conversation, &name, &mut names).await?;
        }
        Ok(())
    }

    async fn conversation(
        &mut self,
        to: &Path,
        conversation: &Conversation,
        assistant: &str,
        names: &mut Names,
    ) -> Result<(), Error> {
        let details = self.session.ai().conversation(conversation.id).await?;
        let mut text = format!("# {}\n", conversation.title);
        for entry in details.entries {
            let mut said = Vec::new();
            let who = match entry.body {
                EntryBody::Person { content } => {
                    for content in content {
                        match content {
                            Content::Text { text } => said.push(text),
                            // The file itself comes with the files of the person.
                            Content::File { name, .. } => said.push(format!("Attached file: {name}")),
                            Content::Image { media_type, data } => {
                                let Ok(picture) = BASE64.decode(data.as_bytes()) else { continue };
                                let ending = media_type.rsplit('/').next().unwrap_or("png");
                                let name = names.file(&format!("{}.{ending}", conversation.title));
                                self.write(to.join(&name), picture).await?;
                                said.push(format!("![]({})", name.replace(' ', "%20")));
                            }
                        }
                    }
                    "You"
                }
                EntryBody::Ai { parts, .. } => {
                    said.extend(parts.into_iter().filter_map(|part| match part {
                        AiPart::Text { text } => Some(text),
                        _ => None,
                    }));
                    assistant
                }
                _ => continue,
            };
            said.retain(|said| !said.trim().is_empty());
            if !said.is_empty() {
                text.push_str(&format!("\n**{who}**, {}\n\n{}\n", moment(entry.created_at), said.join("\n\n")));
            }
        }
        let name = names.file(&format!("{} {}.md", day(conversation.created_at), conversation.title));
        self.write(to.join(name), text).await
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn day(at: Timestamp) -> String {
    at.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d").to_string()
}

fn moment(at: Timestamp) -> String {
    at.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string()
}
