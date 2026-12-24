//! What a program says about itself.

use std::collections::{BTreeMap, BTreeSet};

use hub_protocol::plugins::{About, ActionAbout, Given, Setting, SettingKind};
use serde::Deserialize;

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
    has: Has,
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
}

impl Manifest {
    /// Says what is wrong in words for whoever wrote the program.
    pub fn read(said: &str, only_public: bool) -> Result<Self, String> {
        let said: Said = serde_json::from_str(said).map_err(|error| format!("const plugin does not fit: {error}"))?;
        let Said { name, icon, about, mut settings, reaches, tables, actions, has } = said;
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
        let about = About { name: name.trim().into(), icon: icon.into(), about: about.trim().into(), settings, reaches };
        Ok(Self { about, tables, actions, has, hosts })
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
            let value = if setting.kind == SettingKind::Secret && setting.once { value } else { value.trim().to_owned() };
            if value.contains('\0') || value.len() > 10_000 {
                return Err(format!("{} does not fit", setting.label));
            }
            let value = match setting.kind {
                SettingKind::Address if !value.is_empty() => {
                    address(&value)?.as_str().trim_end_matches('/').to_owned()
                }
                SettingKind::Choice if !value.is_empty() && !setting.options.iter().any(|it| it.value == value) => {
                    return Err(format!("“{value}” is not one of the choices for {}", setting.label));
                }
                _ => value,
            };
            tidy.insert(name, value);
        }
        Ok(tidy)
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
