//! Keeps a plugin going: starts its program, and starts it again when it ends or fails.

use std::{sync::Arc, time::Duration};

use hub_home::RESTORE_POINTS;
use hub_protocol::{
    house::{APPLIANCES, PARTS, ROOMS},
    plugins::PluginState,
};
use serde_json::Value;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::{
    Added, Plugins, appliances, old_appliances,
    program::{self, Outcome, Task},
    tables::Tables,
};

/// When a program does not say when to run it again.
const USUALLY: f64 = 300.;
const FIRST_PAUSE: Duration = Duration::from_secs(5);
const LONGEST_PAUSE: Duration = Duration::from_secs(300);
/// One that worked for this long has only lost its connection, which nobody has to hear of if it is back at once.
const WORKED: Duration = Duration::from_secs(60);
const LOOK_AFTER: Duration = Duration::from_secs(5);

/// Works until `added.stop`.
pub(crate) async fn keep_up(plugins: Plugins, added: Arc<Added>) {
    // The one before may still be on its way out.
    let _at_work = added.at_work.lock().await;
    let stop = added.stop.clone();
    tokio::select! {
        () = stop.cancelled() => {}
        () = tend(&plugins, &added.tables) => {}
        () = work(&plugins, &added) => {}
    }
}

/// The same for the hub's own smart home.
pub(crate) async fn keep_up_own(plugins: Plugins, stop: CancellationToken) {
    let own = &plugins.0.own;
    tokio::select! {
        () = stop.cancelled() => {}
        () = tend(&plugins, &own.tables) => {}
        () = own.keep_up(|| plugins.0.makers.known(), |wish, device, command| plugins.grant(wish, device, command)) => {}
        () = plugins.lend_devices() => {}
        () = settle(&plugins) => {}
    }
}

/// What nobody keeps up with any more must not look as if it could be used.
pub(crate) async fn rest(added: Arc<Added>) {
    let _at_work = added.at_work.lock().await;
    if added.stop.is_cancelled() {
        return;
    }
    let tables = &added.tables;
    if let Err(error) = async {
        tables.open().await?;
        tables.lose_touch().await
    }
    .await
    {
        tracing::warn!("The devices of a plugin that rests may look as if they could be reached: {error}");
    }
}

fn is_now(plugins: &Plugins, added: &Added, state: PluginState) {
    let mut known = added.state.write();
    if *known != state {
        let name = added.manifest.as_ref().map_or("A plugin", |manifest| &manifest.about.name);
        match &state {
            PluginState::Working => tracing::info!("{name} is connected"),
            PluginState::Trouble { why, broken: false } => tracing::warn!("{name} isn't connected: {why}"),
            PluginState::Trouble { why, broken: true } => tracing::warn!("{name} has an error: {why}"),
            PluginState::Unfinished | PluginState::Starting => {}
        }
        *known = state;
        drop(known);
        plugins.tell();
    }
}

async fn work(plugins: &Plugins, added: &Arc<Added>) {
    let Ok(manifest) = added.manifest.clone() else { return };
    let mut failures = 0;
    loop {
        let started = Instant::now();
        let outcome = match added.tables.open().await {
            Err(error) => {
                tracing::warn!("The tables of {} cannot be opened: {error}", manifest.about.name);
                match error {
                    crate::tables::TableError::Wrong(why) => Outcome::Broken(why),
                    crate::tables::TableError::Home(_) => Outcome::refused("The hub can't access its database"),
                }
            }
            Ok(()) if !manifest.has.keep_up => {
                is_now(plugins, added, PluginState::Working);
                return std::future::pending().await;
            }
            Ok(()) => {
                let mut world = plugins.world(added, &manifest).await;
                let (known, there) = (plugins.clone(), Arc::downgrade(added));
                world.works = Arc::new(move || {
                    if let Some(added) = there.upgrade() {
                        is_now(&known, &added, PluginState::Working);
                    }
                });
                program::run(added.code.clone(), world, Task::KeepUp, added.stop.clone(), None).await
            }
        };
        let mut wants = None;
        let (why, broken) = match outcome {
            Outcome::Stopped => return,
            Outcome::Done(seconds) => {
                failures = 0;
                is_now(plugins, added, PluginState::Working);
                let seconds = if seconds == Value::Null { USUALLY } else { seconds.as_f64().unwrap_or(USUALLY) };
                tokio::time::sleep(Duration::from_secs_f64(seconds.clamp(1., 24. * 3600.))).await;
                continue;
            }
            Outcome::Refused { why, again } => {
                wants = again;
                (why, false)
            }
            Outcome::Asks { why, .. } => (why, false),
            Outcome::Broken(why) => (why, true),
        };
        added.log.note(&if broken { format!("Error in the program: {why}") } else { why.clone() });
        if !broken && wants.is_none() && started.elapsed() > WORKED && added.state() == PluginState::Working {
            failures = 0;
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        is_now(plugins, added, PluginState::Trouble { why, broken });
        if let Err(error) = added.tables.lose_touch().await {
            tracing::warn!("The devices of {} may look as if they could be reached: {error}", manifest.about.name);
        }
        let usual = (FIRST_PAUSE * 2_u32.pow(failures)).min(LONGEST_PAUSE);
        let pause = wants.map_or(usual, |seconds| Duration::from_secs_f64(seconds.clamp(1., 24. * 3600.)));
        failures = (failures + 1).min(8);
        tokio::time::sleep(pause).await;
    }
}

/// Writes down what had to wait, and everything when somebody went back to a restore point.
async fn tend(plugins: &Plugins, tables: &Tables) {
    let mut news = plugins.0.live.listen_for_all();
    let mut often = tokio::time::interval(LOOK_AFTER);
    loop {
        let done = tokio::select! {
            _ = often.tick() => tables.catch_up().await,
            change = news.next() => match change {
                Some(change) if change.has(RESTORE_POINTS) => tables.write_again().await,
                Some(_) => continue,
                None => return std::future::pending().await,
            },
        };
        if let Err(error) = done {
            tracing::debug!("A plugin could not write down everything: {error}");
        }
    }
}

/// Keeps the names of rooms and the parts of appliances in the table with the devices, also when somebody has changed one
/// with a query, or went back to a restore point. Those that were imported and waited for a device get it.
async fn settle(plugins: &Plugins) {
    const TOPICS: &[&str] = &[ROOMS, "house_places", "entities", APPLIANCES, PARTS, RESTORE_POINTS];
    let mut news = plugins.0.live.listen_for_all();
    loop {
        if let Err(error) = appliances::settle_all(plugins.home()).await {
            tracing::warn!("The rooms of devices may have old names: {error}");
        }
        if let Err(error) = old_appliances::settle(plugins.home()).await {
            tracing::warn!("Imported lamps and appliances may be missing: {error}");
        }
        plugins.0.own.changes.look();
        loop {
            match news.next().await {
                Some(change) if TOPICS.iter().any(|topic| change.has(topic)) => break,
                Some(_) => {}
                None => return std::future::pending().await,
            }
        }
    }
}
