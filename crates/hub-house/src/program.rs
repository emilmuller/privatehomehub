//! The smart home as a program.

use std::{
    io,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use futures::{StreamExt, stream::FuturesUnordered};
use hub_house_line::{Ask, Caller, Door, FOLDER, News, RESTORED, Reply};
use hub_matter::Keys;
use hub_tv::look_around;
use hub_thread::{Antenna, Join, Network, Port, SPEED};
use serde_json::Value;
use tokio::{
    sync::{broadcast::error::RecvError, mpsc, watch},
    time::sleep,
};
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

use crate::{Backup, House, Matter, Secrets, SmartHome, SmartHomeError};

/// Says which one it is in the log as well, because it can run on for a while after the hub has a new version.
const VERSION: &str = match option_env!("HOMEHUB_VERSION") {
    Some(version) if !version.is_empty() => version,
    _ => env!("CARGO_PKG_VERSION"),
};
/// openthread says much about each step on its way into a network. That a device doesn't answer is in the log already, with
/// its name.
const LOG: &str = "info,openthread=warn,rs_matter=warn,rs_matter_transport::mrp=off";
/// The shortest and the longest time until the antenna is looked for again.
const FIRST_WAIT: Duration = Duration::from_secs(2);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
const LOOK_FOR_RESTORED: Duration = Duration::from_secs(2);

/// The smart home of your Private Home Hub. It runs next to the hub and keeps in touch with your devices.
#[derive(Parser)]
#[command(name = "homehub-smart-home", version = VERSION)]
struct Arguments {
    /// The folder with the data of the hub. The smart home has a folder of its own in it.
    #[arg(long, env = "HOMEHUB_DATA")]
    data: Option<PathBuf>,
    /// The port of the antenna, such as COM4 or /dev/ttyACM0. Without it, the smart home looks for one.
    #[arg(long, env = "HOMEHUB_ANTENNA")]
    antenna: Option<String>,
    /// Write the log into files, and stop when whoever started this is gone.
    #[arg(long, hide = true)]
    kept: bool,
    #[command(subcommand)]
    command: Option<Job>,
}

#[derive(Subcommand)]
enum Job {
    /// Run the smart home. This is the default.
    Run,
    /// Import your Matter devices, their history and the Thread network from a backup of Home Assistant.
    Import { backup: PathBuf },
}

/// Runs the program with the arguments it was started with.
pub fn run() -> anyhow::Result<ExitCode> {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let done = runtime.block_on(start());
    // A thread may still wait for the end of the input.
    runtime.shutdown_background();
    done
}

async fn start() -> anyhow::Result<ExitCode> {
    let arguments = Arguments::parse();
    let data = match &arguments.data {
        Some(folder) => std::path::absolute(folder)?,
        None if hub_service::is_this() => hub_service::data_folder()?,
        None => dirs::data_local_dir().context("Set --data")?.join("PrivateHomeHub").join("server"),
    };
    let filter = EnvFilter::try_from_env("HOMEHUB_LOG").unwrap_or_else(|_| EnvFilter::new(LOG));
    let log = tracing_subscriber::fmt().with_env_filter(filter).with_target(false);
    if arguments.kept {
        let files = RollingFileAppender::builder().rotation(Rotation::DAILY).filename_prefix("smart-home");
        let files = files.filename_suffix("log").max_log_files(14).build(data.join("logs"))?;
        log.with_ansi(false).with_writer(files).init();
        // There is nobody to see it otherwise.
        std::panic::set_hook(Box::new(|panic| tracing::error!("{panic}")));
    } else {
        log.with_writer(io::stderr).init();
    }
    tracing::info!("Version {VERSION}");
    let (folder, restored) = (data.join(FOLDER), data.join(RESTORED));
    std::fs::create_dir_all(&folder)?;
    let Some(mut door) = Door::open(&folder).await? else {
        anyhow::bail!("The smart home is already running with this data");
    };
    if restored.exists() {
        drop(door);
        take_restored(&data)?;
        door = Door::open(&folder).await?.context("Another smart home has just started with this data")?;
    }
    let done = match arguments.command {
        Some(Job::Import { backup }) => import(&folder, &backup),
        None | Some(Job::Run) => {
            let end = async {
                tokio::select! {
                    () = is_left(), if arguments.kept => {}
                    result = stop_signal() => drop(result),
                    // Whoever keeps this program running starts it again.
                    () = appears(&restored), if arguments.kept => tracing::info!("Starting again with what was restored"),
                }
            };
            live(&folder, arguments.antenna.as_deref(), door, end).await
        }
    };
    if let Err(error) = &done {
        tracing::error!("The smart home stopped: {error:#}");
    }
    done.map(|()| ExitCode::SUCCESS)
}

/// Puts the smart home out of a backup in the place of the one there is, which must not run. If the power goes out
/// meanwhile, the next start goes on.
pub fn take_restored(data: &Path) -> anyhow::Result<()> {
    let (folder, restored) = (data.join(FOLDER), data.join(RESTORED));
    if !restored.exists() {
        return Ok(());
    }
    Secrets::open(&restored)?.join_anew()?;
    if folder.exists() {
        std::fs::remove_dir_all(&folder)?;
    }
    std::fs::rename(restored, folder)?;
    tracing::info!("The restored smart home is in place");
    Ok(())
}

async fn appears(path: &Path) {
    while !path.exists() {
        sleep(LOOK_FOR_RESTORED).await;
    }
}

fn import(folder: &Path, backup: &Path) -> anyhow::Result<()> {
    let backup = Backup::open(backup, folder)?;
    let home = SmartHome::open(folder)?;
    home.take_backup(&backup)?;
    println!("Imported {} devices", backup.devices.len());
    println!("Imported {} values that Home Assistant has recorded", home.take_history(&backup));
    home.keep();
    Ok(())
}

/// Until `end`.
async fn live(folder: &Path, antenna: Option<&str>, door: Door, end: impl Future<Output = ()>) -> anyhow::Result<()> {
    let home = SmartHome::open(folder)?;
    home.start_rules()?;
    tokio::spawn(home.clone().learn());
    tokio::spawn(home.clone().keep_plans());
    tokio::spawn(home.clone().live_with_other_apps());
    let players = home.clone();
    tokio::spawn(async move { players.live_with_players(look_around(players.looks_for_players())).await });
    let done = tokio::select! {
        () = serve(home.clone(), door) => Ok(()),
        done = keep_in_touch(&home, antenna, end) => done,
    };
    home.stop_rules();
    home.keep();
    done
}

/// Lives with the devices, and begins anew when somebody imports others with other keys.
pub(crate) async fn keep_in_touch(
    home: &SmartHome,
    antenna: Option<&str>,
    end: impl Future<Output = ()>,
) -> anyhow::Result<()> {
    let mut end = std::pin::pin!(end);
    loop {
        let mut is_over = false;
        let until = async {
            tokio::select! {
                () = &mut end => is_over = true,
                () = home.begins_anew() => {}
            }
        };
        with_keys(home, antenna, until).await?;
        if is_over {
            return Ok(());
        }
        home.lets_go();
        home.change_keys().await;
    }
}

/// Lives with the devices, with and without an antenna.
async fn with_keys(home: &SmartHome, antenna: Option<&str>, end: impl Future<Output = ()>) -> anyhow::Result<()> {
    let keys = match home.secrets().matter()? {
        Some(keys) => keys,
        None => {
            let keys = Keys::new()?;
            home.secrets().keep_matter(&keys)?;
            keys
        }
    };
    let (say, heard) = mpsc::unbounded_channel();
    let house = House::open(&keys, &home.nodes(), home.removed()?, say, home.secrets().sessions()).await?;
    let matter =
        Matter { devices: house.devices.clone(), around: house.around.clone(), thread: house.in_network.subscribe() };
    let (ends, ended) = watch::channel(false);
    tokio::join!(
        async {
            end.await;
            // First of all, so that a device says again to the next start what nobody here would hear any more.
            let connections = house.devices.rest().await;
            if let Err(error) = home.secrets().keep_connections(&connections) {
                tracing::warn!(%error, "Every device has to connect again");
            }
            ends.send_replace(true);
        },
        home.live(matter, heard, is_over(ended.clone())),
        keep_antenna(home, &house, antenna, ended),
    );
    Ok(())
}

async fn is_over(mut ended: watch::Receiver<bool>) {
    let _ = ended.wait_for(|ended| *ended).await;
}

/// Looks for the antenna for as long as there is none, and is in the Thread network when there is one.
async fn keep_antenna(home: &SmartHome, house: &House, named: Option<&str>, ended: watch::Receiver<bool>) {
    let mut wait = FIRST_WAIT;
    let mut last_problem = String::new();
    loop {
        let opened = tokio::select! {
            opened = join(home, house, named) => opened,
            () = is_over(ended.clone()) => return,
        };
        match opened {
            Ok(network) => {
                tracing::info!("The antenna answers");
                (wait, last_problem) = (FIRST_WAIT, String::new());
                let mut state = network.state();
                tokio::select! {
                    () = say_role(&mut state) => tracing::warn!("The antenna is gone"),
                    () = is_over(ended.clone()) => return network.stop().await,
                }
            }
            Err(error) => {
                let problem = format!("{error:#}");
                // The same words every minute would hide everything else.
                if problem != last_problem {
                    tracing::warn!("{problem}");
                    last_problem = problem;
                }
            }
        }
        tokio::select! {
            () = sleep(wait) => wait = (wait * 2).min(LONGEST_WAIT),
            // Somebody may have just connected it.
            () = home.wants_thread() => wait = FIRST_WAIT,
            () = is_over(ended.clone()) => return,
        }
    }
}

/// Writes down what this home is in the Thread network, which explains much when devices can't be reached. Ends when the
/// antenna is gone.
async fn say_role(state: &mut watch::Receiver<hub_thread::State>) {
    let mut before = None;
    while state.changed().await.is_ok() {
        let state = state.borrow_and_update();
        let now = Some((state.role, state.short_address));
        if before != now {
            before = now;
            let children = state.neighbors.iter().filter(|neighbor| neighbor.is_child).count();
            let (role, place) = (state.role, format!("{:04x}", state.short_address));
            tracing::info!(?role, place, routers = state.routers.len(), children, "Role in the Thread network");
        }
    }
}

/// Joins the network of this home, or begins one when somebody adds the first device that may need it.
async fn join(home: &SmartHome, house: &House, named: Option<&str>) -> anyhow::Result<Network> {
    let secrets = home.secrets();
    let dataset = loop {
        if let Some(dataset) = secrets.thread()? {
            break dataset;
        }
        home.wants_thread().await;
        find(named)?;
        tracing::info!("Beginning a new Thread network");
        secrets.keep_thread(&hub_thread::new_network())?;
    };
    let port = find(named)?;
    let join = Join { dataset: dataset.to_vec(), saved: secrets.remembered()?, keep: secrets.remember() };
    Ok(house.join(port, join).await?)
}

/// The port that somebody has named, or the first one with an antenna that nobody else uses.
fn find(named: Option<&str>) -> anyhow::Result<Port> {
    if let Some(path) = named {
        return Port::open(path, SPEED).with_context(|| format!("The antenna on {path} isn't available"));
    }
    let mut problem = anyhow::anyhow!("No antenna is connected");
    for Antenna { path, model } in Antenna::all()? {
        match Port::open(&path, SPEED) {
            Ok(port) => {
                tracing::info!("Using the {model} on {path}");
                return Ok(port);
            }
            Err(error) => problem = anyhow::Error::new(error).context(format!("The {model} on {path} isn't available")),
        }
    }
    Err(problem)
}

/// Talks with the hub, and with more than one if there are several for a moment. Never returns.
pub async fn serve(home: SmartHome, door: Door) {
    loop {
        match door.wait().await {
            Ok(caller) => drop(tokio::spawn(talk(home.clone(), caller))),
            Err(error) => {
                tracing::warn!(%error, "The hub can't reach the smart home");
                sleep(FIRST_WAIT).await;
            }
        }
    }
}

async fn talk(home: SmartHome, mut caller: Caller) {
    // Commands begin in the order in which they came, and one that takes long holds up nobody.
    let mut at_work = FuturesUnordered::new();
    loop {
        tokio::select! {
            asked = caller.next() => {
                let Some((ask, reply)) = asked else { return };
                if ask == Ask::Follow {
                    follow(&home, &caller, reply);
                } else {
                    at_work.push(async { reply.send(reply_to(&home, ask).await.map_err(|error| error.to_string())) });
                }
            }
            Some(()) = at_work.next() => {}
        }
    }
}

fn follow(home: &SmartHome, caller: &Caller, reply: Reply) {
    let say = caller.news();
    let (rows, mut news) = home.follow();
    reply.send(Ok(Value::Null));
    say(News::All { rows });
    say(News::Adding { adding: home.adding() });
    for message in home.messages() {
        say(message);
    }
    let home = home.clone();
    tokio::spawn(async move {
        loop {
            let one = match news.recv().await {
                Ok(one) => one,
                Err(RecvError::Closed) => return,
                // Too much has happened at once, so everything is told anew.
                Err(RecvError::Lagged(_)) => {
                    let rows;
                    (rows, news) = home.follow();
                    say(News::Adding { adding: home.adding() });
                    News::All { rows }
                }
            };
            if !say(one) {
                return;
            }
        }
    });
}

async fn reply_to(home: &SmartHome, ask: Ask) -> Result<Value, SmartHomeError> {
    let written = |written: Result<Value, serde_json::Error>| {
        written.map_err(|error| SmartHomeError::Refused(format!("This can't be shown: {error}")))
    };
    match ask {
        Ask::Follow => Ok(Value::Null),
        Ask::Do { row, command } => home.order(&row, &command).await.map(|()| Value::Null),
        Ask::Look { device } => written(serde_json::to_value(home.look(device)?)),
        Ask::Network { peek } => written(serde_json::to_value(home.network(peek))),
        Ask::Graph { device, graph } => {
            let home = home.clone();
            let graph = tokio::task::spawn_blocking(move || home.graph(device, &graph)).await;
            written(serde_json::to_value(graph.map_err(io::Error::from)??))
        }
        Ask::LookInto { backup } => written(serde_json::to_value(home.look_into(backup).await?)),
        Ask::Saved { backup, service } => written(serde_json::to_value(home.saved_for(backup, &service).await?)),
        Ask::Called { backup, service } => written(serde_json::to_value(home.called(backup, &service).await?)),
        Ask::Import { backup, all } => {
            let imported = home.import(backup).await?;
            written(if all { serde_json::to_value(imported) } else { serde_json::to_value(imported.into_parts().0) })
        }
        Ask::Copy { to } => {
            let home = home.clone();
            let copied = tokio::task::spawn_blocking(move || home.copy_to(&to)).await;
            copied.map_err(io::Error::from)?.map(|()| Value::Null)
        }
        Ask::Rename { row, name } => home.rename(&row, &name).map(|()| Value::Null),
        Ask::Add { new } => written(serde_json::to_value(home.add(new)?)),
        Ask::StopAdding => {
            home.stop_adding();
            Ok(Value::Null)
        }
        Ask::Air { adding, from } => written(serde_json::to_value(home.air_tasks(adding, from).await)),
        Ask::Heard { adding, report } => {
            home.air_heard(adding, report);
            Ok(Value::Null)
        }
        Ask::Nearby { looks } => written(serde_json::to_value(home.nearby(looks))),
        Ask::Play { device, medium } => home.play(device, medium).await.map(|()| Value::Null),
        Ask::Cover { device, cover } => written(serde_json::to_value(home.cover(device, cover).await?)),
        Ask::DismissNearby { which, dismissed } => home.dismiss_nearby(&which, dismissed).map(|()| Value::Null),
        Ask::AddNearby { which } => written(serde_json::to_value(home.add_nearby(&which)?)),
        Ask::Remove { device } => written(serde_json::to_value(home.remove(device).await?)),
        Ask::Software => written(serde_json::to_value(home.software())),
        Ask::Offer { offers, checked } => {
            home.offer(offers, checked);
            Ok(Value::Null)
        }
        Ask::Update { device } => home.update(device).map(|()| Value::Null),
        Ask::Install { device, file } => home.install(device, &file).map(|()| Value::Null),
        Ask::StopUpdate { device, problem } => home.stop_update(device, problem).map(|()| Value::Null),
        Ask::Invite { device } => written(serde_json::to_value(home.invite(device).await?)),
        Ask::Rules { files } => home.set_rules(files).map(|()| Value::Null),
        Ask::Preview { files, about, days } => written(serde_json::to_value(home.preview(files, &about, days).await?)),
        Ask::TryOut { files, about } => written(serde_json::to_value(home.try_out(files, about).await?)),
        Ask::RulesNow => written(serde_json::to_value(home.rules_now().await?)),
        Ask::InCode => written(serde_json::to_value(home.in_code().await?)),
        Ask::Place { place } => home.set_place(&place).map(|()| Value::Null),
        Ask::Weather { hours } => home.set_weather(&hours).map(|()| Value::Null),
        Ask::Electricity { currency, prices } => home.set_electricity(&currency, &prices).map(|()| Value::Null),
        Ask::Used { from, to, columns } => written(serde_json::to_value(home.used(from, to, columns)?)),
        Ask::OtherApps { change } => written(serde_json::to_value(home.other_apps(change).await?)),
        Ask::InOtherApps { rows } => home.in_other_apps(rows).map(|()| Value::Null),
        Ask::Rooms { rooms } => home.set_rooms(rooms).await.map(|()| Value::Null),
        Ask::Guests { guests, all } => home.hear_guests(guests, all).map(|()| Value::Null),
        Ask::Appliances { appliances } => home.set_appliances(appliances).map(|()| Value::Null),
        Ask::Did { wish, problem } => {
            home.guest_did(wish, problem);
            Ok(Value::Null)
        }
        Ask::ByHand { device, command } => {
            home.guest_by_hand(device, &command);
            Ok(Value::Null)
        }
    }
}

/// Whoever keeps this program running holds the other end of its input for as long as they are there.
async fn is_left() {
    let (say, said) = tokio::sync::oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        drop(say);
    });
    let _ = said.await;
}

#[cfg(unix)]
async fn stop_signal() -> io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = terminate.recv() => Ok(()),
    }
}

#[cfg(windows)]
async fn stop_signal() -> io::Result<()> {
    use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
    let (mut pause, mut close, mut shutdown) = (ctrl_break()?, ctrl_close()?, ctrl_shutdown()?);
    tokio::select! {
        result = tokio::signal::ctrl_c() => result,
        _ = pause.recv() => Ok(()),
        _ = close.recv() => Ok(()),
        _ = shutdown.recv() => Ok(()),
    }
}
