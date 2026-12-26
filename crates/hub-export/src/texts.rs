use std::path::Path;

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
    pub async fn tops(&self) -> Result<Vec<(Audience, String)>, Error> {
        let spaces = self.session.tree(None).await?.spaces.into_iter().map(|top| (top.space, top.name));
        Ok(spaces.filter(|(of, _)| *of != Audience::Home || self.wanted.shared).collect())
    }

    /// What was said, without the steps in between. Another hub gets those, too, in the folder `exact`.
    pub async fn assistant(&mut self, to: &Path, exact: &Path) -> Result<(), Error> {
        let conversations = self.session.ai().all_conversations().await?;
        let name = self.session.assistant().await?.name;
        let mut names = Names::default();
        for (done, conversation) in conversations.iter().enumerate() {
            self.tell(Part::Assistant, done, conversations.len());
            self.conversation(to, conversation, &name, &mut names).await?;
            let copy = self.session.ai().copy_conversation(conversation.id).await?;
            self.write(exact.join(format!("{}.json", conversation.id)), crate::json(&copy)?).await?;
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

pub fn day(at: Timestamp) -> String {
    at.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d").to_string()
}

pub fn moment(at: Timestamp) -> String {
    at.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string()
}
