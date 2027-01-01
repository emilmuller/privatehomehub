//! Connects the hub with something new. See `hub-plugins`.

use std::time::Duration;

use hub_plugins::{Ability, GUIDE};
use hub_protocol::{
    children::ChildArea,
    plugins::{About, BuildPlugin, ChangePlugin, Given, PluginProgram, PluginState, Plugins, SettingKind, Step},
};
use hub_words::shortened;
use schemars::JsonSchema;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use super::{
    Failure, Job, Output, Request, Sent, Work, cut,
    edits::{Edit, edited},
    given::in_words,
};
use crate::{
    account::{Account, WorksFor},
    deeds::HubRequest,
};

const LONGEST_ANSWER: usize = 24_000;
/// How long a new program may take to show whether it works.
const TRY_FOR: Duration = Duration::from_secs(10);

/// Asks the hub in the name of the person, because only its owner can add plugins.
async fn ask<T: DeserializeOwned>(
    work: &Work,
    method: &'static str,
    path: String,
    body: Option<Value>,
) -> Result<T, Failure> {
    let WorksFor::Person { user, .. } = &work.account.works_for else { return Err(Failure("Not here".into())) };
    let hands = work.account.hub.hands().ok_or_else(|| Failure("The hub is still starting".into()))?;
    let (status, answer) = hands.ask(*user, HubRequest { method, path, body }).await?;
    match status {
        200..300 => Ok(serde_json::from_value(answer)?),
        403 => Err(Failure("Only administrators can view and add plugins".into())),
        _ => Err(Failure(answer["title"].as_str().unwrap_or("That failed").into())),
    }
}

async fn find(work: &Work, name: &str) -> Result<PluginProgram, Failure> {
    let all: Plugins = ask(work, "GET", "/plugins".into(), None).await?;
    let is_meant = |id: String, known: &str| id == name.trim() || known.to_lowercase() == name.trim().to_lowercase();
    let found = all.added.iter().find(|plugin| is_meant(plugin.id.to_string(), &plugin.about.name));
    let found = found.ok_or_else(|| Failure(format!("There is no plugin called “{name}”")))?;
    ask(work, "GET", format!("/plugins/{}/program", found.id), None).await
}

fn state(plugin: &hub_protocol::plugins::Plugin) -> String {
    if plugin.paused {
        return "paused".into();
    }
    match &plugin.state {
        PluginState::Unfinished => {
            let labels = plugin.about.settings.iter().map(|setting| setting.label.as_str());
            let labels = labels.collect::<Vec<_>>().join(", ");
            format!("waits until someone sets it up in the app under Settings, Connections ({labels})")
        }
        PluginState::Starting => "starting".into(),
        PluginState::Working => "works".into(),
        PluginState::Trouble { why, broken: false } => format!("isn't working and will be tried again: {why}"),
        PluginState::Trouble { why, broken: true } => format!("has an error in its program: {why}"),
    }
}

/// What it did lately, for whoever has to improve it.
fn report(program: &PluginProgram) -> String {
    let tables = program.tables.iter().map(|(table, rows)| {
        let table = if table == "devices" { "house_devices" } else { table };
        format!("- {table}: {rows} rows")
    });
    let lines = |lines: Vec<String>| if lines.is_empty() { "None".to_owned() } else { lines.join("\n") };
    format!(
        "Id: {}\nState: {}\n\n## Its tables\n{}\n\n## Recent log\n{}",
        program.plugin.id,
        state(&program.plugin),
        lines(tables.collect()),
        lines(program.log.clone())
    )
}

#[derive(Deserialize, JsonSchema)]
pub struct LookInput {
    /// The name or id of one, to see its program, how it is doing and what it noted. Leave it out to learn how to
    /// build one and see which there are.
    #[serde(default)]
    name: Option<String>,
}

pub struct LookAtPlugins;

impl Job for LookAtPlugins {
    type Input = LookInput;
    const NAME: &'static str = "look_at_plugins";
    const ABOUT: &'static str = "Plugins connect the hub with something else: a smart home, a service on the internet, \
        a device in the network at home. This shows which there are, which ones come with the hub, how they are doing, \
        and how to build one yourself. Read it before save_plugin, and when a plugin does not work.";

    fn title(input: &Self::Input) -> String {
        match &input.name {
            Some(name) => format!("Checking the plugin “{name}”"),
            None => "Checking the plugins".into(),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        if let Some(name) = input.name.filter(|name| !name.trim().is_empty()) {
            let program = find(work, &name).await?;
            let code = &program.code;
            let kind = if program.plugin.made_here { "" } else { "It comes with the hub, so you cannot change it.\n" };
            let name = &program.plugin.about.name;
            return Ok(format!("# {name}\n{kind}{}\n\n## Its program\n```js\n{code}\n```", report(&program)).into());
        }
        let all: Plugins = ask(work, "GET", "/plugins".into(), None).await?;
        let mut text = String::from("# In use\n");
        for plugin in &all.added {
            text.push_str(&format!("- {}: {} It {}.\n", plugin.about.name, plugin.about.about, state(plugin)));
        }
        if all.added.is_empty() {
            text.push_str("None yet.\n");
        }
        text.push_str(
            "\n# Come with the hub\nIf one of them fits, do not build another. The owner adds it in the app under \
             Settings, Connections, and enters passwords there. Never ask for a password here.\n",
        );
        all.offers.iter().for_each(|offer| text.push_str(&format!("- {}: {}\n", offer.about.name, offer.about.about)));
        Ok(format!("{text}\n{GUIDE}").into())
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// The name or id of one that you built before, to change it. Leave it out for a new one.
    #[serde(default)]
    plugin: Option<String>,
    /// The whole program. Needed for a new one.
    #[serde(default)]
    code: Option<String>,
    /// Instead of the code, replaces parts of the program there is.
    #[serde(default)]
    edits: Vec<Edit>,
    /// Settings that the person told you, such as the address of a device, by name. Never passwords and keys: people
    /// enter those in the app.
    #[serde(default)]
    settings: Map<String, Value>,
    /// What is new, in one sentence for the person.
    why: String,
}

impl SaveInput {
    async fn code(&self, work: &Work) -> Result<(Option<uuid::Uuid>, String), Failure> {
        match (&self.plugin, &self.code, self.edits.is_empty()) {
            (None, Some(code), true) => Ok((None, code.clone())),
            (Some(name), code, no_edits) => {
                let known = find(work, name).await?;
                let code = match (code, no_edits) {
                    (Some(code), true) => code.clone(),
                    (None, false) => edited(&known.code, &self.edits)?,
                    (None, true) => known.code,
                    (Some(_), false) => return Err(Failure("Give only one of code and edits".into())),
                };
                Ok((Some(known.plugin.id), code))
            }
            _ => Err(Failure("A new plugin needs code".into())),
        }
    }

    fn given(&self, about: &About) -> Result<Given, Failure> {
        let given = self.settings.iter().map(|(name, value)| {
            let is_secret = |setting: &hub_protocol::plugins::Setting| setting.kind == SettingKind::Secret;
            if about.settings.iter().any(|setting| setting.name == *name && is_secret(setting)) {
                return Err(Failure(format!("{name} is a secret, which the person enters in the app")));
            }
            Ok((name.clone(), value.as_str().map_or_else(|| value.to_string(), str::to_owned)))
        });
        given.collect()
    }
}

pub struct SavePlugin;

impl Job for SavePlugin {
    type Input = SaveInput;
    const NAME: &'static str = "save_plugin";
    const ABOUT: &'static str = "Builds or changes a plugin, which then keeps running on the hub. Read look_at_plugins \
        first. The owner of the hub has to agree and sees what it connects with. Nothing is saved if the program cannot \
        be read. You get to know how its first run went, so correct it until it works, and look at the rows it wrote.";
    const CHANGES: bool = true;
    const BUILDS: &[&str] = &["code", "edits"];

    /// It goes on running, with whatever it reaches.
    fn is_lasting(_: &Self::Input) -> bool {
        true
    }

    fn title(input: &Self::Input) -> String {
        match &input.plugin {
            Some(name) => format!("Updating the plugin “{name}”"),
            None => "Building a plugin".into(),
        }
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let (known, code) = input.code(work).await?;
        // Nobody should have to agree to something that does not work anyway.
        let about = work.account.hub.plugins.read(&code).await?;
        let given = input.given(&about)?;
        let question = match known {
            Some(_) => format!("Change the plugin “{}”?", about.name),
            None => format!("Add the plugin “{}” to the hub?", about.name),
        };
        let entered = about.settings.iter().filter(|setting| setting.kind == SettingKind::Address);
        let entered = entered.map(|setting| match given.get(&setting.name) {
            Some(address) => address.clone(),
            None => format!("what you enter as “{}”", setting.label),
        });
        let reaches: Vec<String> = about.reaches.iter().cloned().chain(entered).collect();
        let reaches = if reaches.is_empty() { "nothing".into() } else { reaches.join(", ") };
        let (about, why) = (&about.about, &input.why);
        Ok(Some(Request {
            keys: vec!["plugin:build".into()],
            question,
            details: format!("{about}\nConnects to: {reaches}\n{why}"),
            code,
            ..Request::default()
        }))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let (id, code) = input.code(work).await?;
        let build = BuildPlugin { id, code, why: input.why.clone() };
        let step = ask(work, "POST", "/plugins/build".into(), Some(serde_json::to_value(build)?)).await?;
        let Step::Done { plugin } = step else { return Err(Failure("It asks for something unexpected".into())) };
        let given = input.given(&plugin.about)?;
        if !given.is_empty() {
            let change = serde_json::to_value(ChangePlugin { given: Some(given), paused: None })?;
            if let Step::Asks { why, .. } = ask(work, "POST", format!("/plugins/{}", plugin.id), Some(change)).await? {
                return Ok(format!(
                    "Saved, but it isn't running yet: {why}. The person enters all of its settings in the app under \
                     Settings, Connections."
                )
                .into());
            }
        }
        let until = tokio::time::Instant::now() + TRY_FOR;
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let program: PluginProgram = ask(work, "GET", format!("/plugins/{}/program", plugin.id), None).await?;
            if program.plugin.state != PluginState::Starting || tokio::time::Instant::now() > until {
                return Ok(format!("Saved.\n{}", report(&program)).into());
            }
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct UseInput {
    /// What you do, in a few words of the person's language. They see it.
    what: String,
    /// The name of the plugin.
    plugin: String,
    action: String,
    /// What the action takes.
    #[serde(default)]
    input: Map<String, Value>,
}

fn ability(account: &Account, input: &UseInput) -> Result<Ability, Failure> {
    let mut all = account.hub.plugins.abilities();
    let meant = input.plugin.trim().to_lowercase();
    all.retain(|ability| ability.actions.contains_key(&input.action));
    let found = all.into_iter().find(|it| it.name.to_lowercase() == meant || it.plugin.to_string() == meant);
    found.ok_or_else(|| Failure(format!("There is no action {} in a plugin called {}", input.action, input.plugin)))
}

pub struct UsePlugin;

impl Job for UsePlugin {
    type Input = UseInput;
    const NAME: &'static str = "use_plugin";
    const ABOUT: &'static str = "Does one of the actions that plugins offer, see “Plugins” in what you know. What they \
        bring into the home is in tables, so look there first, and use_devices is for devices.";
    const CHANGES: bool = true;
    const CARE: Option<ChildArea> = Some(ChildArea::Devices);

    fn title(input: &Self::Input) -> String {
        input.what.clone()
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let ability = ability(&work.account, input)?;
        let careful = ability.actions[&input.action].careful;
        // What it is given leaves the home.
        if !careful && !work.keeps_to_itself() {
            return Ok(None);
        }
        let details = in_words(work, &Value::Object(input.input.clone())).await?;
        Ok(Some(Request {
            keys: vec![format!("plugin:{}:{}", ability.plugin, input.action)],
            question: format!("{}?", input.what.trim_end_matches(['.', '?', '!'])),
            details: format!("{}: {}\n{details}", ability.name, ability.actions[&input.action].about).trim_end().into(),
            code: format!("{}\n{}", input.action, serde_json::to_string_pretty(&input.input).unwrap_or_default()),
            can_always: !careful,
            ..Request::default()
        }))
    }

    async fn care(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let careful = ability(&work.account, input)?.actions[&input.action].careful;
        if careful { Self::permission(work, input).await } else { Ok(None) }
    }

    async fn sent(work: &Work, input: &Self::Input) -> Result<Vec<Sent>, Failure> {
        let ability = ability(&work.account, input)?;
        if ability.reaches.is_empty() {
            return Ok(vec![]);
        }
        let what = format!("{}: {}", ability.name, serde_json::Value::from(input.input.clone()));
        Ok(vec![Sent { to: ability.reaches.join(", "), what: shortened(&what, 500) }])
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let ability = ability(&work.account, &input)?;
        let answer = work.account.hub.plugins.act(ability.plugin, &input.action, input.input.into()).await?;
        Ok(if answer.is_null() { "Done.".into() } else { cut(&answer.to_string(), LONGEST_ANSWER).into() })
    }
}

/// What the plugins offer, besides devices.
pub fn known(account: &Account) -> Option<String> {
    let lines =
        account.hub.plugins.abilities().into_iter().filter(|it| !it.actions.is_empty() || !it.tables.is_empty());
    let lines = lines.map(|ability| {
        let tables = ability.tables.keys().cloned().collect::<Vec<_>>().join(", ");
        let tables = if tables.is_empty() { String::new() } else { format!(" It fills {tables}.") };
        let actions = ability.actions.iter().map(|(name, action)| {
            let input = if action.input.is_empty() { "" } else { action.input.as_str() };
            format!("\n  - {name}({input}): {}", action.about)
        });
        format!("- {}.{tables}{}", ability.name, actions.collect::<String>())
    });
    let lines: Vec<_> = lines.collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}
