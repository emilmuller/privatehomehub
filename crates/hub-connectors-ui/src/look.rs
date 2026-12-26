//! How connectors and what they can do are put into words, wherever they appear.

use hub_client::protocol::connectors::{Connector, ConnectorPlace, ConnectorState, ConnectorTool, Does, Offer, Right};
use hub_ui::Picked;

/// What the assistant does before it uses a tool, in the order in which people see it.
pub const RIGHTS: [Right; 3] = [Right::Allow, Right::Ask, Right::Block];

pub fn rights() -> Vec<Picked> {
    vec![
        Picked::from("Allow").note("Your assistant uses it when it helps."),
        Picked::from("Ask first").note("Your assistant asks you every time."),
        Picked::from("Block").note("Your assistant can't use it."),
    ]
}

/// Where the requests go, such as `github.com`.
pub fn site(place: &ConnectorPlace) -> String {
    match place {
        ConnectorPlace::Internet { site, .. } => site.clone(),
        ConnectorPlace::AtHome { address } => host(address),
        ConnectorPlace::Program { command } => command.clone(),
        ConnectorPlace::Unknown => "Unknown".into(),
    }
}

/// The address as it is, for whoever wants to know exactly.
pub fn address(place: &ConnectorPlace) -> &str {
    match place {
        ConnectorPlace::Internet { address, .. } | ConnectorPlace::AtHome { address } => address,
        ConnectorPlace::Program { command } => command,
        ConnectorPlace::Unknown => "",
    }
}

pub fn host(link: &str) -> String {
    link.split("://").last().and_then(|rest| rest.split(['/', '?']).next()).unwrap_or(link).to_owned()
}

/// Who gets what the assistant sends there, for whoever is about to add it.
pub fn where_it_goes(offer: &Offer) -> String {
    let site = site(&offer.place);
    match &offer.place {
        ConnectorPlace::Internet { .. } => format!(
            "Your assistant sends its requests to {site}. Whoever runs {site} can see what is in them, such as what to \
             search for or the text to save."
        ),
        ConnectorPlace::AtHome { .. } => {
            format!("Your assistant sends its requests to {site}, a device on your home network.")
        }
        ConnectorPlace::Program { .. } => "It is a program that runs on a computer.".into(),
        ConnectorPlace::Unknown => "Update the app to use this connector.".into(),
    }
}

/// How it is, in one line under its name.
pub fn state(connector: &Connector) -> String {
    let site = site(&connector.place);
    if connector.is_off {
        return format!("{site}. Turned off for your assistant.");
    }
    match &connector.state {
        ConnectorState::Connecting => format!("Connecting to {site}…"),
        ConnectorState::Ready => format!("{site}, {}", tools(connector.tools.len())),
        ConnectorState::Unfinished => "Some settings are missing.".into(),
        ConnectorState::SignIn { reason: Some(reason) } => sentence(reason),
        ConnectorState::SignIn { reason: None } => format!("Sign in to {site} to use it."),
        ConnectorState::Trouble { reason, .. } => format!("{} Your hub tries again automatically.", sentence(reason)),
        ConnectorState::Unknown => "Update the app to see how it is.".into(),
    }
}

/// What a server or the hub said, as a sentence of its own.
pub fn sentence(words: &str) -> String {
    let words = words.trim();
    let mut letters = words.chars();
    let first = letters.next().map(|first| first.to_uppercase().collect::<String>()).unwrap_or_default();
    let end = if words.ends_with(['.', '!', '?', '…']) { "" } else { "." };
    format!("{first}{}{end}", letters.as_str())
}

pub fn tools(count: usize) -> String {
    match count {
        0 => "no tools".into(),
        1 => "1 tool".into(),
        many => format!("{many} tools"),
    }
}

/// The tools that only look something up, and those that can change something.
pub fn by_kind(tools: &[ConnectorTool]) -> [Vec<&ConnectorTool>; 2] {
    let (reads, changes) = tools.iter().partition(|tool| tool.does == Does::Reads);
    [reads, changes]
}

/// The right that all of these have. None if they differ.
pub fn common_right(tools: &[&ConnectorTool]) -> Option<Right> {
    let first = tools.first()?.right;
    tools.iter().all(|tool| tool.right == first).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_sentences() {
        assert_eq!(sentence("the server can't be reached"), "The server can't be reached.");
        assert_eq!(sentence("Your sign-in expired."), "Your sign-in expired.");
        assert_eq!(sentence(""), ".");
    }

    #[test]
    fn finds_the_host() {
        assert_eq!(host("https://mcp.example.com/mcp?a=b"), "mcp.example.com");
        assert_eq!(host("http://192.168.1.4:8123/api"), "192.168.1.4:8123");
    }
}
