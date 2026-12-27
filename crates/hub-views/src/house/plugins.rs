//! Plugins, which connect the hub with devices and services.

use hub_protocol::plugins::{Plugin, PluginState};
use hub_words::{capital, many};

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
            let then = if *broken { "This plugin has an error" } else { "The hub will try again" };
            format!("{why}{end} {then}")
        }
    }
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
        plugin.state = PluginState::Trouble { why: "it does not answer".into(), broken: false };
        assert_eq!(how_it_is(&plugin), "It does not answer. The hub will try again");
        plugin.paused = true;
        assert_eq!(how_it_is(&plugin), "Paused");
    }
}
