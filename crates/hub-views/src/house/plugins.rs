//! Plugins, which connect the hub with devices and services.

use hub_protocol::plugins::{Plugin, PluginState};
use hub_words::{capital, many};

use super::{Note, Opens, Weight};

/// What a plugin is up to, in one line.
pub fn how_it_is(plugin: &Plugin) -> String {
    let devices = (plugin.devices > 0).then(|| many(plugin.devices as usize, "device", "devices"));
    let account = plugin.account.clone();
    let known: Vec<String> = account.into_iter().chain(devices).collect();
    let known = known.join(" · ");
    match &plugin.state {
        _ if plugin.paused => "Paused".into(),
        PluginState::Unfinished => "Needs setup".into(),
        PluginState::Starting => "Starting".into(),
        PluginState::Working if known.is_empty() => plugin.about.about.clone(),
        PluginState::Working => known,
        PluginState::Trouble { why, broken } => {
            let why = capital(why);
            let end = if why.ends_with(['.', '?', '!']) { "" } else { "." };
            // Its second sentence already says what somebody has to do, such as sign in again.
            let says_what_to_do = why.contains(". ");
            match broken {
                true => format!("{why}{end} This plugin has an error."),
                false if says_what_to_do => format!("{why}{end}"),
                false => format!("{why}{end} The hub will try again."),
            }
        }
    }
}

/// What the page with all devices says of plugins. One that has never worked has no device there that could say it.
pub fn notes_of_plugins(added: &[Plugin]) -> Vec<Note> {
    let note = |plugin: &Plugin| {
        let name = &plugin.about.name;
        let words = match &plugin.state {
            _ if plugin.paused => return None,
            PluginState::Starting | PluginState::Working => return None,
            PluginState::Unfinished => format!("{name} isn't set up"),
            PluginState::Trouble { broken: true, .. } => format!("{name} has an error"),
            PluginState::Trouble { broken: false, .. } => format!("{name} isn't connected"),
        };
        Some(Note {
            weight: Weight::Mind,
            icon: "unlink",
            words,
            devices: Vec::new(),
            act: None,
            opens: Opens::Connections,
        })
    };
    added.iter().filter_map(note).collect()
}

#[cfg(test)]
mod tests {
    use hub_protocol::plugins::{About, Given};
    use uuid::Uuid;

    use super::*;

    #[test]
    fn a_plugin_says_how_it_is() {
        let about = About {
            name: "Lamps".into(),
            icon: "idea".into(),
            about: "All your lamps.".into(),
            settings: Vec::new(),
            reaches: Vec::new(),
        };
        let mut plugin = Plugin {
            id: Uuid::nil(),
            about,
            account: Some("Our house".into()),
            made_here: true,
            paused: false,
            state: PluginState::Working,
            devices: 3,
            given: Given::new(),
            secrets: Vec::new(),
        };
        assert_eq!(how_it_is(&plugin), "Our house · 3 devices");
        let notes = |plugin: &Plugin| -> Vec<String> {
            notes_of_plugins(std::slice::from_ref(plugin)).into_iter().map(|note| note.words).collect()
        };
        assert!(notes(&plugin).is_empty());
        plugin.state = PluginState::Trouble { why: "it does not answer".into(), broken: false };
        assert_eq!(how_it_is(&plugin), "It does not answer. The hub will try again.");
        let expired = "Your sign-in has expired. Sign in again";
        plugin.state = PluginState::Trouble { why: expired.into(), broken: false };
        assert_eq!(how_it_is(&plugin), format!("{expired}."));
        assert_eq!(notes(&plugin), ["Lamps isn't connected"]);
        plugin.paused = true;
        assert_eq!(how_it_is(&plugin), "Paused");
        assert!(notes(&plugin).is_empty(), "somebody wanted that");
    }
}
