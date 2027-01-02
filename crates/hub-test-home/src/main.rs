//! Runs a hub with a family in it: Bob, who owns the hub, and Alice, Emma, Leo and Rose. The password of everybody who
//! has an account is `123`. Whatever happens to its data does not matter.
//!
//! It is filled the way people would do it, through `hub-client`. A feature that wants something to show adds a module
//! next to [`family`] and calls it in [`fill`].

mod access;
mod apps;
mod attachments;
mod calendar;
mod chats;
mod children;
mod clinic;
mod coding;
mod companies;
mod computers;
mod connectors;
mod contacts;
mod day;
mod designs;
mod details;
mod family;
mod features;
mod files;
mod filing;
mod fork;
mod friends;
mod groups;
mod guests;
mod house;
mod ideas;
mod keepsakes;
mod letters;
mod look;
mod mail;
mod newer;
mod photos;
mod places;
mod posts;
mod practice;
mod pretend_ai;
mod pretend_prices;
mod pretend_web;
mod pretend_yr;
mod projects;
mod real_ai;
mod recovery;
mod story;
mod tasks;
mod team_work;
mod to_do;
mod wiki;

use std::{
    collections::BTreeMap,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::Context;
use clap::Parser;
use family::Family;
use hub_client::protocol::{APPS_PORT, DEFAULT_PORT, Location, TEST_HOME_PORT, TEST_HOME_WEB_PORT, WEB_PORT};
use hub_pretend_mail::PretendMail;
use hub_server::{Config, Hub};
use tracing_subscriber::EnvFilter;

/// A hub with a ready-made family in it. Sign in as bob, alice, emma or rose with the password 123.
#[derive(Parser)]
#[command(name = "homehub-test-home")]
struct Arguments {
    #[command(flatten)]
    config: Config,
    /// Start again with a new home. The hub stays the same one for the apps that know it.
    #[arg(long)]
    fresh: bool,
    /// Make the weather and the prices for electricity up instead of asking for them.
    #[arg(long)]
    pretend_weather: bool,
    /// Add an event that starts ten minutes after everything is ready, for whatever counts down to it.
    #[arg(long)]
    starts_soon: bool,
    /// Start a second home as well, with friends who are connected with this one: kari and nils, with the same password.
    #[arg(long)]
    friends: bool,
    /// Let these friends run their own version of the hub, with features that the first home does not have.
    #[arg(long, requires = "friends")]
    fork: bool,
    /// Write down what everybody sees in the home that is running, or say what is different from what was written down.
    #[arg(long, value_name = "FILE")]
    look: Option<PathBuf>,
    /// Back up a new home, restore it as a new hub, and say what is different there. Fails if anything is.
    #[arg(long, conflicts_with_all = ["practice_backup", "practice_restore_from"])]
    practice_restore: bool,
    /// The first half of that: back up a new home into this folder, which can then go to another computer.
    #[arg(long, value_name = "FOLDER")]
    practice_backup: Option<PathBuf>,
    /// The second half: restore the home from such a folder on this computer.
    #[arg(long, value_name = "FOLDER", conflicts_with = "practice_backup")]
    practice_restore_from: Option<PathBuf>,
    /// Let devices, browsers and other homes in from the internet, through the relay that is chosen in the app. Everybody
    /// knows the passwords here, so this is only for a moment.
    #[arg(long)]
    online: bool,
    /// Lets people sign in with their password in a browser although everybody knows it. For trying that on this computer.
    #[arg(long, requires = "site")]
    browsers_here: bool,
    #[command(flatten)]
    ai: real_ai::RealAi,
}

/// Marks a folder as one that may be emptied.
const MARK: &str = "this-is-a-test-home";

fn main() -> anyhow::Result<()> {
    hub_server::program(start)
}

async fn start() -> anyhow::Result<()> {
    anyhow::ensure!(cfg!(debug_assertions), "The test home has a password everyone knows. It is for development only.");
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_env("HOMEHUB_LOG").unwrap_or_else(|_| EnvFilter::new(hub_server::LOG)))
        .with_target(false)
        .with_writer(std::io::stderr)
        .init();
    let arguments = Arguments::parse();
    let Arguments { mut config, look, fork, practice_restore, practice_backup, practice_restore_from, ai, .. } =
        arguments;
    let loses_home = practice_restore || practice_backup.is_some();
    let fresh = arguments.fresh || loses_home;
    // What changes by itself in the meantime would look like something that did not come back.
    let is_practice = loses_home || practice_restore_from.is_some();
    let pretend_weather = arguments.pretend_weather || is_practice;
    // It takes long, and every photo that was looked at meanwhile would change which ones Home shows.
    config.no_photo_search |= is_practice;
    // They are only neighbors on the same computer.
    let friends = arguments.friends || practice_restore;
    if config.data.is_none() {
        config.data =
            Some(dirs::data_local_dir().context("please set --data")?.join("PrivateHomeHub").join("test-home"));
    }
    // A real hub can run next to this one. And with such a password, nobody else on the network should be able to try.
    if config.listen.port() == DEFAULT_PORT {
        config.listen = SocketAddr::from(([127, 0, 0, 1], TEST_HOME_PORT));
    }
    if let Some(file) = look {
        return write_down(config.listen, friends, &file).await;
    }
    if config.apps_listen.port() == APPS_PORT {
        config.apps_listen.set_port(APPS_PORT + 1);
    }
    if config.web_listen.port() == WEB_PORT {
        config.web_listen = SocketAddr::from(([127, 0, 0, 1], TEST_HOME_WEB_PORT));
    }
    // With a password that everybody knows, no other home may come here. Guests of a meeting have no use for it. Whoever
    // starts a relay for this home wants to be somewhere else with it, such as in a browser.
    config.homes_only_here = config.relays.is_empty() && !arguments.online;
    let data = config.data()?;
    prepare(&data, fresh)?;
    empty(&data.join("phones"), &["emma", "rose"])?;

    config.pretend_web = Some(pretend_ai::start(config.listen).await?);
    connectors::start().await;
    if pretend_weather {
        config.weather_service = Some(pretend_yr::start().await?);
        config.electricity_service = Some(pretend_prices::start().await?);
    }
    config.logo_service = Some(companies::start().await?);
    let post = mail::open(practice_restore_from.as_deref().unwrap_or(&data)).await?;
    config.mail_service = Some(post.address().to_owned());
    if let Some(folder) = practice_restore_from {
        return is_same(practice::restore(&config, false, &folder).await?);
    }
    config.any_password_in_browsers = arguments.browsers_here;
    let hub = Hub::start(&config).await?;
    if let Some(link) = &hub.setup_link {
        tracing::info!("A family moves in");
        let family = Family::move_in(link).await?;
        fill(&family, config.listen, &data, &post).await?;
        family.leave().await?;
    } else if let Err(error) = newer::bring(hub.address, &data, &post).await {
        // Such as when somebody has chosen another password meanwhile.
        tracing::warn!("What is new cannot be tried in this home: {error:#}");
    }
    if let Err(error) = newer::automate(hub.address, &data).await {
        tracing::warn!("The automations cannot be tried in this home: {error:#}");
    }
    let friends = if friends { Some(friends::start(&config, hub.address, &data, fork).await?) } else { None };
    if let Some(folder) = practice_backup {
        return practice::lose(hub, &data, friends.is_some(), &folder).await;
    }
    if practice_restore {
        let folder = data.with_added_extension("practice");
        if folder.exists() {
            remove(&folder)?;
        }
        practice::lose(hub, &data, friends.is_some(), &folder).await?;
        let differences = practice::restore(&config, friends.is_some(), &folder).await?;
        if let Some(friends) = friends {
            friends.stop().await?;
        }
        return is_same(differences);
    }
    chats::stay(hub.address, &data).await;
    computers::stay(hub.address, &data).await;
    if hub.setup_link.is_some() || ai.is_wanted() {
        ai.take_over(hub.address).await?;
    }
    if arguments.browsers_here {
        tracing::info!(
            "In a browser, until the home has a web address: http://localhost:{}",
            config.apps_listen.port()
        );
    }
    if arguments.starts_soon {
        calendar::start_soon(hub.address).await?;
    }
    pretend_ai::be_watched();
    tracing::info!(
        "The test home is ready on {}. Sign in as bob, alice, emma or rose with the password 123",
        hub.address
    );
    tokio::signal::ctrl_c().await?;
    tracing::info!("Stopping");
    if let Some(friends) = friends {
        friends.stop().await?;
    }
    hub.stop().await
}

fn is_same(differences: usize) -> anyhow::Result<()> {
    anyhow::ensure!(differences == 0, "Not everything came back");
    Ok(())
}

async fn write_down(hub: SocketAddr, friends: bool, file: &Path) -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let mut seen = look::look(hub, &["bob", "alice", "emma", "rose"], folder.path()).await?;
    if friends {
        seen.extend(look::look(friends::address(hub), &["kari", "nils"], folder.path()).await?);
    }
    if file.exists() {
        let differences = look::differences(&serde_json::from_slice(&fs::read(file)?)?, &seen);
        differences.iter().for_each(|difference| println!("{difference}"));
        println!("{} things compared, {} differences", seen.len(), differences.len());
    } else {
        fs::write(file, serde_json::to_vec_pretty(&seen)?)?;
        println!("{} things written down", seen.len());
    }
    Ok(())
}

/// What there is to see. Every feature adds its own.
async fn fill(family: &Family, hub: SocketAddr, data: &Path, post: &PretendMail) -> anyhow::Result<()> {
    newer::has_everything(data)?;
    let home = Location {
        address: "Skogveien 7, 0758 Oslo, Norge".into(),
        latitude: 60.0204,
        longitude: 10.6402,
        country: Some("NO".into()),
    };
    family.bob.set_location(&home).await?;
    family.bob.allow_weather(true).await?;
    apps::connect(family).await?;
    connectors::connect(&family.bob).await?;
    house::build(&family.bob).await?;
    // Some of them come to events.
    contacts::save(family).await?;
    calendar::fill(family).await?;
    places::save(&family.alice).await?;
    let parents = details::save(family).await?;
    features::save(family).await?;
    to_do::for_a_surprise(&family.bob, parents).await?;
    let samples = data.join("samples");
    match photos::add(family, &samples).await {
        Ok(()) => family.choose_pictures(&samples).await?,
        // Most likely there is no internet. Everything else works without them.
        Err(error) => tracing::warn!("{error:#}"),
    }
    pretend_ai::connect(&family.bob, hub).await?;
    chats::fill(family, data).await?;
    recovery::save(family).await?;
    groups::plan_a_party(family, data).await?;
    posts::write_all(family).await?;
    files::add(family, &data.join("papers")).await?;
    files::tell_story(&family.bob, data).await?;
    attachments::add(family).await?;
    letters::hand_in(family, &data.join("letters")).await?;
    keepsakes::keep(family, &data.join("papers")).await?;
    mail::fill(family, post, &samples).await?;
    if let Err(error) = wiki::fill(family).await {
        tracing::warn!("The wiki is not complete: {error:#}");
    }
    mail::arrivals::fill(family, post, &samples).await?;
    filing::fill(&family.bob, &data.join("papers")).await?;
    pretend_ai::move_in(&family.bob).await
}

fn prepare(data: &Path, fresh: bool) -> anyhow::Result<()> {
    let mark = data.join(MARK);
    if !data.exists() {
        fs::create_dir_all(data)?;
        fs::write(&mark, "Everything in this folder can be deleted.\n")?;
    }
    anyhow::ensure!(mark.exists(), "{} is not a test home, so I leave it alone", data.display());
    if fresh {
        empty(data, &[MARK, "secrets", "postgres", "models", "samples"])?;
        empty(&data.join("postgres"), &["programs"])?;
        for file in ["secrets/backups.json", "secrets/ai-consents.json"] {
            let file = data.join(file);
            if file.exists() {
                remove(&file)?;
            }
        }
        forget_people(&data.join("secrets"))?;
    }
    Ok(())
}

/// The next family gets accounts of its own. If the mailboxes and passwords of the one before stayed, the hub would go
/// on fetching mail for people who are gone, with a few databases for each, until PostgreSQL has no connection left.
fn forget_people(secrets: &Path) -> anyhow::Result<()> {
    if !secrets.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(secrets)? {
        let entry = entry?;
        // Such as `database-mail_0c4df48a640594`. The databases of the hub itself have no number.
        if entry.file_name().to_str().is_some_and(|name| name.starts_with("database-") && name.contains('_')) {
            remove(&entry.path())?;
        }
    }
    let safe = secrets.join("safe/content.json");
    if safe.exists() {
        // The keys of the AI and of other services are in there too, and those stay.
        let mut content: BTreeMap<String, String> = serde_json::from_slice(&fs::read(&safe)?)?;
        content.retain(|name, _| !name.starts_with("account/") && !name.starts_with("connector"));
        fs::write(&safe, serde_json::to_vec(&content)?)?;
    }
    Ok(())
}

/// Removes everything in a folder except what a new home keeps.
fn empty(folder: &Path, kept: &[&str]) -> anyhow::Result<()> {
    if folder.exists() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if !kept.iter().any(|kept| entry.file_name() == *kept) {
                remove(&entry.path())?;
            }
        }
    }
    Ok(())
}

fn remove(path: &Path) -> anyhow::Result<()> {
    let removed = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    removed.with_context(|| format!("{} cannot be removed. Is the test home still running?", path.display()))
}
