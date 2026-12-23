//! How apps word what happens in chats, the same on every device.

use crate::{
    content::Event,
    identity::Address,
    view::{Body, ChatView, Message},
};

/// Says what happened to the chat.
pub fn what_happened(event: &Event, message: &Message, chat: &ChatView) -> Option<String> {
    let me = chat.me().map(|me| me.address);
    let call =
        |who: &Address, name: &str| if Some(*who) == me { "you".to_owned() } else { first_name(name).to_owned() };
    let who = if message.is_mine { "You".to_owned() } else { first_name(&message.name).to_owned() };
    let is = |person: &str| if person == "you" { "are" } else { "is" };
    Some(match event {
        Event::Renamed { title } if title.is_empty() => format!("{who} took the name of this chat away"),
        Event::Renamed { title } => format!("{who} called this chat “{title}”"),
        Event::Added { who: added, name } => format!("{who} added {}", call(added, name)),
        Event::Removed { who: gone, name } => {
            let gone = call(gone, name);
            capital(&format!("{gone} {} not in this chat any more", is(&gone)))
        }
        Event::AiCame => format!("{who} let the AI in"),
        Event::AiWent => format!("{who} sent the AI away"),
        Event::NewKeys { who: changed, name } => {
            let person = call(changed, name);
            capital(&format!("{person} {} here with new keys, after choosing a new password", is(&person)))
        }
        Event::Unknown => return None,
    })
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// One line that stands for a message, for lists and quotes.
pub fn in_short(message: &Message) -> String {
    match &message.body {
        Body::Text { text, files, .. } if text.trim().is_empty() => match files.as_slice() {
            [file] if file.is_picture() => "📷 Photo".into(),
            [file] if file.is_video() => "🎬 Video".into(),
            [file] => format!("📎 {}", file.name),
            files if files.iter().all(|file| file.is_picture()) => format!("📷 {} photos", files.len()),
            files if files.iter().all(|file| file.is_picture() || file.is_video()) => {
                format!("📷 {} photos and videos", files.len())
            }
            files => format!("📎 {} files", files.len()),
        },
        Body::Text { text, .. } => text.split_whitespace().collect::<Vec<_>>().join(" "),
        Body::TakenBack => "Took a message back".into(),
        Body::Unreadable => "A message this app cannot read".into(),
        Body::Event(_) => String::new(),
    }
}
