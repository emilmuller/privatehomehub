//! What a hub does by itself, from its start until it stops.

use std::{sync::Arc, time::Duration};

use hub_agent::Agents;
use hub_attachments::Attachments;
use hub_backup::Backups;
use hub_calendar::Calendars;
use hub_chat_ai::ChatAi;
use hub_day::Days;
use hub_electricity::ElectricityService;
use hub_features::Features;
use hub_files::Files;
use hub_front::Fronts;
use hub_home::{Entry, Journal, PrivateHome, PrivateHomes};
use hub_homes::Homes;
use hub_jobs::Jobs;
use hub_machine::Machine;
use hub_mail::Mail;
use hub_messages::Messages;
use hub_papers::Reader;
use hub_postgres::Engine;
use hub_posts::Posts;
use hub_remote::Remotes;
use hub_screens::Screens;
use hub_search_models::Models;
use hub_sources::Sources;
use hub_updates::Updates;
use hub_weather::WeatherService;
use hub_wiki::Wikis;
use jiff::SignedDuration;

use crate::{app::App, circles, databases::Databases, emergency, erase, meetings, relay::Relay, with_ai};

/// Begins all of it. The first ones stop first, while the rest can still take what they have.
pub async fn begin(
    app: App,
    databases: &Databases,
    journal: Journal,
    audiences: Vec<hub_index::Audience>,
) -> anyhow::Result<(Jobs, Jobs)> {
    let accounts = databases.vault.owners().await?;
    let readers = readers(databases).await?;
    // The names are those of the pages in the app.
    let mut first_jobs = Jobs::new(&app.crashes);
    first_jobs.keep(
        "Storage and backup",
        (app.home.clone(), app.restore_points.clone(), app.private_homes.clone(), journal),
        |(home, points, private, journal)| {
            automatic_restore_points(PrivateHome { home, restore_points: points }, private, journal)
        },
    );
    first_jobs.keep("Storage and backup", app.private_homes.clone(), PrivateHomes::keep_tidy);
    first_jobs.keep("Calendar", app.calendars.clone(), Calendars::keep_up);
    first_jobs.keep("Calendar", app.calendars.clone(), Calendars::keep_in_line);
    first_jobs.keep("Calendar", app.calendars.clone(), Calendars::keep_in_touch);
    first_jobs.keep("Calendar", (app.clone(), app.private_homes.circles().clone()), |(app, circles)| {
        meetings::follow(app.calendars, app.messages, app.vault, circles, app.live)
    });
    first_jobs.keep("Weather", app.weather.clone(), WeatherService::keep_up);
    first_jobs.keep("Pages", app.screens.clone(), Screens::hear_from_homes);
    first_jobs.keep("Pages", app.clone(), |app| app.screens.keep_rules(app.live, app.vault));
    first_jobs.keep("Photos", app.files.clone(), Files::work);
    first_jobs.keep("Assistant", (app.agents.clone(), accounts), |(agents, accounts)| agents.resume(accounts));
    first_jobs.keep("Assistant", app.clone(), |app| with_ai::tell_about_models(app.agents, app.vault));
    first_jobs.keep("Assistant", app.agents.clone(), Agents::listen_to_what_happens);
    first_jobs.keep("Assistant", (app.agents.clone(), app.vault.clone()), |(agents, vault)| {
        agents.put_files_away(move || {
            let vault = vault.clone();
            Box::pin(async move { Ok(vault.owners().await?) })
        })
    });
    first_jobs.keep("Assistant", app.chat_ai.clone(), ChatAi::work);
    let mut jobs = Jobs::new(&app.crashes);
    if let Some(engine) = databases.engine() {
        jobs.keep("Storage and backup", engine, Engine::keep_running);
    }
    jobs.keep("Storage and backup", app.backups.clone(), Backups::work);
    jobs.keep("Messages", app.messages.clone(), Messages::work);
    jobs.keep("Home", app.days.clone(), Days::work);
    jobs.keep("Calendar", app.days.clone(), Days::keep_absences);
    jobs.keep("Home", app.fronts.clone(), Fronts::work);
    jobs.keep("Document reading", (app.papers.clone(), readers), |(papers, readers)| papers.work(readers));
    jobs.keep("Smart home", (app.automations.clone(), app.agents.clone()), |(automations, agents)| {
        automations.keep_up(messages_to(agents))
    });
    jobs.keep("Smart home", (app.automations.clone(), app.weather.clone()), |(automations, weather)| {
        automations.say_weather(forecast_of(weather))
    });
    jobs.keep("Smart home", app.electricity.clone(), ElectricityService::keep_up);
    jobs.keep("Smart home", app.electricity.clone(), ElectricityService::tell_smart_home);
    jobs.keep("Smart home", app.remotes.clone(), Remotes::keep_up);
    jobs.keep("Mail", app.mail.clone(), Mail::work);
    jobs.keep("Posts", app.posts.clone(), Posts::work);
    jobs.keep("Photos", app.sources.clone(), Sources::work);
    jobs.keep("Updates", app.updates.clone(), Updates::work);
    jobs.keep("Hub computer", app.machine.clone(), Machine::work);
    jobs.keep("Customize", app.features.clone(), Features::work);
    jobs.keep("Other homes", app.homes.clone(), Homes::work);
    jobs.keep("Search", (app.index.clone(), audiences, app.live.clone()), |(index, audiences, live)| {
        index.work(audiences, live)
    });
    jobs.keep("Search", app.search_models.clone(), Models::work);
    jobs.keep("Search", app.attachments.clone(), Attachments::work);
    jobs.keep("Wiki", app.wikis.clone(), Wikis::work);
    jobs.keep("Sign-in and security", app.vault.clone(), emergency::count_hours);
    jobs.keep("People", app.clone(), circles::sweep);
    jobs.keep("Remote access", app.relay.clone(), Relay::work);
    jobs.keep("Sign-in and security", app, erase::go_on);
    Ok((first_jobs, jobs))
}

/// What an automation says to somebody is a notification like those of the assistant.
fn messages_to(agents: Agents) -> hub_rules::Tell {
    Arc::new(move |hub_rules::Message { user, person, words, from }| {
        let agents = agents.clone();
        Box::pin(async move {
            if let Err(error) = agents.tell(user, person, &from, &words).await {
                tracing::warn!("A message of an automation isn't delivered: {error:#}");
            }
        })
    })
}

/// The same forecast that people see.
fn forecast_of(weather: WeatherService) -> hub_rules::Forecast {
    Arc::new(move |latitude, longitude| {
        let weather = weather.clone();
        Box::pin(async move { weather.at(latitude, longitude).await.map(|all| all.hours).unwrap_or_default() })
    })
}

/// Everybody who may have handed in something before the hub was started.
async fn readers(databases: &Databases) -> anyhow::Result<Vec<Reader>> {
    let mut readers = Vec::new();
    for (user, person) in databases.vault.owners().await? {
        if databases.private_homes.is_there(user).await? {
            readers.push(Reader { user, person });
        }
    }
    Ok(readers)
}

/// Everybody who can find something: the family, each account, each circle, and each chat that the AI is in.
pub async fn audiences(databases: &Databases, chat_ai: &ChatAi) -> anyhow::Result<Vec<hub_index::Audience>> {
    use hub_index::Audience::{Home, Own};
    let accounts = databases.vault.owners().await?.into_iter().map(|(user, _)| user);
    let circles = databases.private_homes.circles().all().into_iter().map(|circle| circle.id);
    let own = accounts.chain(circles).chain(chat_ai.memories().await).map(Own);
    Ok(std::iter::once(Home).chain(own).collect())
}

/// Checks every hour, because a computer at home is not always on when the day is over.
async fn automatic_restore_points(shared: PrivateHome, private: PrivateHomes, journal: Journal) {
    let mut hours = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        hours.tick().await;
        for PrivateHome { home, restore_points } in std::iter::once(shared.clone()).chain(private.opened()) {
            let made = match restore_points.create_if_due(SignedDuration::from_hours(24)).await {
                Ok(Some(_)) => Entry::hub("restore-point", "Created a restore point"),
                Ok(None) => continue,
                Err(error) => {
                    tracing::error!("A daily restore point failed: {error}");
                    Entry::hub("restore-point", "Couldn't create a restore point")
                        .failed("The database reported a problem")
                }
            };
            journal.write_into(&home, made.because("Once a day, if something changed")).await;
        }
    }
}
