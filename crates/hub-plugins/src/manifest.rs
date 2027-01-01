//! What a program says about itself.

use std::collections::{BTreeMap, BTreeSet};

use hub_protocol::plugins::{About, ActionAbout, Given, Setting, SettingKind};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{
    outside::{Doors, Host, address},
    tables::{self, TableAbout, is_name},
};

/// More than anybody would fill in.
const MOST_SETTINGS: usize = 20;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    #[serde(default)]
    name: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    about: String,
    #[serde(default)]
    settings: Vec<Setting>,
    #[serde(default)]
    reaches: Vec<String>,
    #[serde(default)]
    tables: BTreeMap<String, TableAbout>,
    #[serde(default)]
    actions: BTreeMap<String, ActionAbout>,
    #[serde(default)]
    moves_from: BTreeMap<String, BTreeMap<String, String>>,
    has: Has,
}

/// What Home Assistant knew to connect with the same service, in the words of the plugin.
#[derive(Default)]
pub struct Moved {
    /// What somebody would have entered.
    pub given: Given,
    /// What `sign_in` would have kept.
    pub kept: BTreeMap<String, String>,
}

/// The functions that are there.
#[derive(Debug, Clone, Deserialize)]
pub struct Has {
    pub sign_in: bool,
    pub keep_up: bool,
    pub control: bool,
    pub actions: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct Manifest {
    pub about: About,
    pub tables: BTreeMap<String, TableAbout>,
    pub actions: BTreeMap<String, ActionAbout>,
    pub has: Has,
    hosts: Vec<Host>,
    /// By what Home Assistant calls its connection with the same service: our names for what it has saved, and its own.
    moves_from: BTreeMap<String, BTreeMap<String, String>>,
}

impl Manifest {
    /// Says what is wrong in words for whoever wrote the program.
    pub fn read(said: &str, only_public: bool) -> Result<Self, String> {
        let said: Said = serde_json::from_str(said).map_err(|error| format!("const plugin does not fit: {error}"))?;
        let Said { name, icon, about, mut settings, reaches, tables, actions, moves_from, has } = said;
        if name.trim().is_empty() || name.chars().count() > 40 {
            return Err("The plugin needs a name of at most 40 letters".into());
        }
        if about.trim().is_empty() {
            return Err("The plugin has to say in about what it is good for".into());
        }
        let Some(icon) = hub_icons::find(&icon) else {
            let similar = hub_icons::similar(&icon).join(", ");
            return Err(format!("There is no icon {icon}. There is {similar}"));
        };
        if settings.len() > MOST_SETTINGS {
            return Err(format!("More than {MOST_SETTINGS} settings are too many"));
        }
        let mut names = BTreeSet::new();
        for setting in &mut settings {
            if !is_name(&setting.name) || !names.insert(setting.name.clone()) {
                return Err(format!("“{}” cannot be the name of a setting, or it is there twice", setting.name));
            }
            if setting.label.trim().is_empty() {
                setting.label = setting.name.replace('_', " ");
            }
            if (setting.kind == SettingKind::Choice) == setting.options.is_empty() {
                return Err(format!("{} needs options if it is a choice, and none otherwise", setting.name));
            }
            if setting.once && !has.sign_in {
                return Err(format!("{} is only there once, so there has to be a function sign_in", setting.name));
            }
        }
        let hosts = reaches.iter().map(|host| Host::read(host, only_public)).collect::<Result<_, _>>()?;
        tables::check(&tables)?;
        if let Some(name) = actions.keys().find(|name| !has.actions.contains(*name) || !is_name(name)) {
            return Err(format!("The action {name} needs a function of that name in const actions"));
        }
        if let Some(name) = has.actions.iter().find(|name| !actions.contains_key(*name)) {
            return Err(format!("const plugin has to describe the action {name} in its actions"));
        }
        if !has.keep_up && !has.control && actions.is_empty() {
            return Err("The plugin does nothing. It needs keep_up, control or actions".into());
        }
        let about =
            About { name: name.trim().into(), icon: icon.into(), about: about.trim().into(), settings, reaches };
        Ok(Self { about, tables, actions, has, hosts, moves_from })
    }

    pub fn setting(&self, name: &str) -> Option<&Setting> {
        self.about.settings.iter().find(|setting| setting.name == name)
    }

    /// Takes out what somebody typed around it, and says in words for people what is wrong.
    pub fn tidy(&self, given: Given) -> Result<Given, String> {
        let mut tidy = Given::new();
        for (name, value) in given {
            let Some(setting) = self.setting(&name) else { return Err(format!("There is no setting {name}")) };
            // A password may begin or end with a space.
            let value =
                if setting.kind == SettingKind::Secret && setting.once { value } else { value.trim().to_owned() };
            if value.contains('\0') || value.len() > 10_000 {
                return Err(format!("{} does not fit", setting.label));
            }
            let value = match setting.kind {
                SettingKind::Address if !value.is_empty() => address(&value)?.as_str().trim_end_matches('/').to_owned(),
                SettingKind::Choice if !value.is_empty() && !setting.options.iter().any(|it| it.value == value) => {
                    return Err(format!("“{value}” is not one of the choices for {}", setting.label));
                }
                _ => value,
            };
            tidy.insert(name, value);
        }
        Ok(tidy)
    }

    /// Whether this connects with the same as `service` of Home Assistant.
    pub fn is_like(&self, service: &str) -> bool {
        self.moves_from.contains_key(service)
    }

    /// What Home Assistant has `saved` for `service`. Nothing if somebody has to sign in again.
    pub fn moved(&self, service: &str, saved: &Map<String, Value>) -> Option<Moved> {
        let mut moved = Moved::default();
        for (name, theirs) in self.moves_from.get(service)? {
            let value = saved.get(theirs)?.as_str().filter(|value| !value.trim().is_empty())?.to_owned();
            let all = if self.setting(name).is_some() { &mut moved.given } else { &mut moved.kept };
            all.insert(name.clone(), value);
        }
        moved.given = self.tidy(moved.given).ok()?;
        let signs_in = moved.kept.is_empty();
        self.missing(signs_in, |name| moved.given.contains_key(name)).is_none().then_some(moved)
    }

    /// The first setting that somebody still has to fill in. `is_there` knows what is kept.
    pub fn missing(&self, signs_in: bool, is_there: impl Fn(&str) -> bool) -> Option<&Setting> {
        let needed = |setting: &&Setting| !setting.optional && (signs_in || !setting.once);
        self.about.settings.iter().filter(needed).find(|setting| !is_there(&setting.name))
    }

    /// Where the program may go with these settings.
    pub fn doors(&self, clients: &crate::outside::Clients, given: &Given) -> Doors {
        let addresses = self.about.settings.iter().filter(|setting| setting.kind == SettingKind::Address);
        let entered = addresses.filter_map(|setting| address(given.get(&setting.name)?).ok()).collect();
        Doors::new(clients.clone(), entered, self.hosts.clone())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_sign_in_moves_along() {
        let manifest = |moves_from: Value, once: bool| {
            let said = json!({
                "name": "Heat pump", "icon": "thermostat", "about": "Warms.", "reaches": ["api.example.com"],
                "settings": [{ "name": "email" }, { "name": "password", "kind": "secret", "once": once }],
                "moves_from": moves_from,
                "has": { "sign_in": true, "keep_up": true, "control": false, "actions": [] },
            });
            Manifest::read(&said.to_string(), true).unwrap()
        };
        let saved = json!({ "username": " bob@example.com", "token": "abc", "password": "right" });
        let saved = saved.as_object().unwrap();
        let with_token = manifest(json!({ "melcloud": { "email": "username", "token": "token" } }), true);
        let moved = with_token.moved("melcloud", saved).unwrap();
        assert_eq!((moved.given["email"].as_str(), moved.kept["token"].as_str()), ("bob@example.com", "abc"));
        assert!(with_token.moved("hue", saved).is_none() && !with_token.is_like("hue"));
        assert!(with_token.moved("melcloud", json!({ "username": "bob@example.com" }).as_object().unwrap()).is_none());

        // Without a token, it signs in itself.
        let with_password = manifest(json!({ "home": { "email": "username", "password": "password" } }), false);
        let moved = with_password.moved("home", saved).unwrap();
        assert!(moved.kept.is_empty() && moved.given["password"] == "right");
        assert!(manifest(json!({ "home": { "email": "username" } }), false).moved("home", saved).is_none());
    }
}
