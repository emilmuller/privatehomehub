use std::path::Path;

use data_encoding::BASE64;
use hub_client::{
    Error,
    protocol::{
        Audience,
        ai::{AiPart, Content, Conversation, EntryBody, Schedule, Watch, When},
        calendar::CalendarContent,
        data::TASKS,
    },
};
use hub_views::tasks;
use hub_words::Region;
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

    /// What it does by itself, in one file. Another hub gets it exactly.
    pub async fn tasks(&mut self, to: &Path, exact: &Path) -> Result<(), Error> {
        let mut tasks = self.session.ai().schedules().await?;
        tasks.retain(comes_along);
        if tasks.is_empty() {
            return Ok(());
        }
        let text: String = tasks.iter().map(task_in_words).collect();
        self.write(to.join("Scheduled tasks.md"), format!("# Scheduled tasks\n{text}")).await?;
        self.write(exact.join(TASKS), crate::json(&tasks)?).await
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

/// Whether another hub can do something with a task.
fn comes_along(task: &Schedule) -> bool {
    // The other hub finds the instruction in the wiki and makes a task for it by itself.
    let is_for_an_instruction = task.instruction.is_some();
    let waits_for_an_answer = matches!(task.watches, Some(Watch::Answer(_)));
    let is_over = !task.enabled && matches!(task.when, When::Once(_));
    task.is_ready && !is_for_an_instruction && !waits_for_an_answer && !is_over
}

/// A task with everything that somebody needs to give it to somebody else.
fn task_in_words(task: &Schedule) -> String {
    // Nobody knows when somebody reads this. So it has days with their year instead of “tomorrow”, and not what comes next.
    let long_ago = Timestamp::UNIX_EPOCH.to_zoned_datetime(TimeZone::system());
    let next_at = task.next_at.filter(|_| matches!(task.when, When::Once(_)));
    // Like the other times in the files, these do not go by what is usual somewhere.
    let when = tasks::when(&Schedule { next_at, ..task.clone() }, &long_ago, &Region::from_locale("en-GB"));
    let mut texts = vec![when.as_str(), task.words.trim(), task.instructions.trim()];
    texts.retain(|text| !text.is_empty());
    format!("\n## {}\n\n{}\n", task.title, texts.join("\n\n"))
}

pub fn day(at: Timestamp) -> String {
    at.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d").to_string()
}

pub fn moment(at: Timestamp) -> String {
    at.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string()
}
