//! New versions of this app. They come from the hub, which has the app that was made together with it. So nobody ever
//! has to look for one, and an app never needs what its hub does not have yet.
//!
//! 1. Whenever the app reaches its hub, [`look`] asks for a newer one and gets it, quietly.
//! 2. It is used the next time the app starts. An app without a window starts again by itself, and one with windows when
//!    somebody says so, with [`use_it`].
//! 3. Every start begins with [`take_over`]. It moves the new app in the place of this one, starts it, and watches. If
//!    the new one does not get to show anything, this one comes back and goes on as if nothing had happened.
//!
//! Where another program picks the version, see `hub-current`, the app asks that one instead: [`follow_choice`] notices
//! when it would open another version now, and [`use_it`] has it do so.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
    time::Duration,
};

use gpui_kit::{App, AsyncApp, Context, Global, SharedString, Task};
use hub_app::{Account, HubIs, QUIET, online};
use hub_client::{Hub, NewApp};
use hub_keeper::{Step, Update, file_name};
use hub_pages_ui::UpdateIsHere;
use hub_release::{VERSION, Version, version};
use hub_ui::{on_desktop::other_windows, unused_for};
use tokio::sync::mpsc::unbounded_channel;

use crate::desk;

/// Said to a new version that has not shown yet that it works.
pub const ON_TRIAL: &str = "--on-trial";
/// Closes the app that runs, and then opens this one.
pub const AGAIN: &str = "--again";

const APP: &str = "homehub";

/// How long a new version may take until it shows something. The first time, a virus scanner looks at it as well.
const PATIENCE: Duration = Duration::from_secs(120);
/// How long it has to go on after that.
const WORKS: Duration = Duration::from_secs(2);
/// Whoever closes the last window may open another one.
const QUIET_FOR: Duration = Duration::from_secs(20);
/// Nobody is at the computer when they have not touched it for so long.
const NOBODY_THERE: Duration = Duration::from_secs(3 * 60);
/// When to ask the hub again that could not give it.
const LATER: Duration = Duration::from_secs(60 * 60);
/// Until then somebody could still want the version before.
const KEEPS_OLD: Duration = Duration::from_secs(3 * 24 * 60 * 60);
/// How often to look whether the program that opened this one picks another version now.
const LOOKS: Duration = Duration::from_secs(10);
/// Putting another version in place takes no longer, so then that program doesn't wait for it either.
const CHANGES_WITHIN: Duration = Duration::from_secs(15 * 60);

/// What there is to know about a new version of this app.
#[derive(Clone, Default)]
pub enum NewVersion {
    #[default]
    None,
    /// `done` goes from 0 to 1.
    Coming { version: Version, done: f32 },
    /// It is here, and only has to be used. Nobody knows its number if another program picked it.
    Here { version: Option<Version>, news: Vec<SharedString> },
    /// It did not work here, so this one came back.
    Refused { version: Version },
}

impl Global for NewVersion {}

/// Asks the hub, for as long as it is here.
struct Looks(#[expect(dead_code)] Task<()>);

impl Global for Looks {}

/// The programs this app is one of. It is asked before the app moves itself away, which would change the answer.
fn programs() -> Option<&'static Update> {
    static PROGRAMS: OnceLock<Option<Update>> = OnceLock::new();
    let find = || {
        let this = std::env::current_exe().ok()?;
        (this.file_name()? == file_name(APP).as_str()).then(|| Update::of(this.parent().unwrap_or(&this), "app"))
    };
    PROGRAMS.get_or_init(find).as_ref()
}

fn data() -> PathBuf {
    hub_app::folder().unwrap_or_default()
}

/// Whether a new version waits to take over from this one.
pub fn is_waiting() -> bool {
    let Some(state) = programs().and_then(Update::state) else { return false };
    match state.step {
        Step::Ready => state.to.parse::<Version>().is_ok_and(|to| to > version()),
        // Whoever watched it was interrupted, such as by a power cut. So it has to show once more that it works.
        Step::Trying => true,
        Step::Proven | Step::GoneBack | Step::ProgramsBack | Step::Over => false,
    }
}

/// Puts the version that waits in the place of this one, and starts it with what this one was `asked`. False if this
/// one goes on, because the new one does not work.
pub fn take_over(asked: &[String]) -> bool {
    let Some(programs) = programs() else { return false };
    let Some(state) = programs.state() else { return false };
    hub_keeper::no_messages_from_windows();
    let started = programs.begin(None).and_then(|_| start(&[&[ON_TRIAL.to_owned()], asked].concat()));
    let works = started
        .map_err(|error| hub_keeper::why_not_started(&error))
        .and_then(|mut new| programs.watch(&mut new, PATIENCE));
    let Err(reason) = works else { return true };
    tracing::error!("Version {} does not work here: {reason}", state.to);
    if let Err(error) = programs.give_up(&reason) {
        tracing::error!(%error, "the app could not be put back");
    }
    // Either this is the version that is back, or it has to be started.
    state.to == VERSION && start(asked).is_ok()
}

/// Whether the program that opened this one, `opener`, would open another one than `this` now. It reads what to open from
/// a file next to it. Nobody can use the new one while that is still being put in place.
fn picks_another(opener: &Path, this: &Path) -> bool {
    let picked = || {
        let current: serde_json::Value =
            serde_json::from_slice(&fs::read(opener.with_file_name("current.json")).ok()?).ok()?;
        fs::canonicalize(current["app"]["program"].as_str()?).ok()
    };
    let changes = fs::metadata(opener.with_file_name("changes")).and_then(|file| file.modified());
    let is_changing = changes.is_ok_and(|since| since.elapsed().is_ok_and(|since| since < CHANGES_WITHIN));
    !is_changing && picked().is_some_and(|picked| fs::canonicalize(this).is_ok_and(|this| this != picked))
}

/// Notices when the program that opened this one picks another version.
fn follow_choice(cx: &mut App) {
    if !hub_ui::is_opened_by_another() {
        return;
    }
    let (Ok(opener), Ok(this)) = (hub_ui::program(), std::env::current_exe()) else { return };
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOKS).await;
            let (opener, this) = (opener.clone(), this.clone());
            if cx.background_executor().spawn(async move { picks_another(&opener, &this) }).await {
                break;
            }
        }
        cx.update(|cx| {
            tracing::info!("Another version of the app is here");
            cx.set_global(NewVersion::Here { version: None, news: Vec::new() });
            use_it_quietly(cx);
        });
    })
    .detach();
}

/// Has the program that opened this one open the version that it picks now.
fn open_choice(asked: &[String]) -> io::Result<std::process::Child> {
    hub_ui::let_others_come_to_front();
    let mut opens = Command::new(hub_ui::program()?);
    // It says itself how the app starts, and this is from the last time.
    for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("HOMEHUB_")) {
        opens.env_remove(name);
    }
    opens.args(asked).spawn()
}

fn start(asked: &[String]) -> io::Result<std::process::Child> {
    let programs = programs().ok_or_else(|| io::Error::other("this app is not installed"))?;
    // The one that starts is the one in front from now on.
    hub_ui::let_others_come_to_front();
    Command::new(programs.programs().join(file_name(APP))).args(asked).spawn()
}

pub fn init(on_trial: bool, cx: &mut App) {
    cx.set_global(NewVersion::default());
    cx.observe_global::<NewVersion>(|cx| {
        let update = match cx.global::<NewVersion>() {
            NewVersion::Here { news, .. } => {
                let hint = news.first().cloned().unwrap_or_else(|| "Your open windows will be restored".into());
                Some(hub_pages_ui::Update { hint, install: use_it })
            }
            NewVersion::None | NewVersion::Coming { .. } | NewVersion::Refused { .. } => None,
        };
        cx.set_global(UpdateIsHere(update));
    })
    .detach();
    if let Some(programs) = programs() {
        programs.forget_old(KEEPS_OLD);
    }
    if on_trial {
        prove(cx);
    }
    cx.observe_global::<HubIs>(|cx| {
        if *cx.global::<HubIs>() == HubIs::There && Account::is_in(cx) {
            look(Account::session(cx).hub().clone(), cx);
        }
    })
    .detach();
    cx.on_window_closed(|cx, _| use_it_quietly(cx)).detach();
    follow_choice(cx);
}

/// Says that this version works, as soon as it has shown something and is still there a moment later.
fn prove(cx: &mut App) {
    let works = || {
        let proven = programs().map(|programs| programs.is_proven(true));
        if let Some(Err(error)) = proven {
            tracing::warn!(%error, "nobody hears that this version works");
        }
    };
    cx.spawn(async move |cx| {
        while !cx.update(|cx| desk::has_arrived(cx)) {
            cx.background_executor().timer(Duration::from_millis(100)).await;
        }
        cx.background_executor().timer(WORKS).await;
        works();
    })
    .detach();
    // Whoever closes it that quickly has seen it.
    cx.on_app_quit(move |cx| {
        if desk::has_arrived(cx) {
            works();
        }
        async {}
    })
    .detach();
}

/// Asks this hub for a newer app, and gets it.
pub fn look(hub: Hub, cx: &mut App) {
    if matches!(cx.global::<NewVersion>(), NewVersion::Coming { .. }) {
        return;
    }
    let looks = cx.spawn(async move |cx| {
        loop {
            let hub = hub.clone();
            match cx.update(|cx| online(cx, async move { hub.newer_app().await })).await {
                Ok(None) => return,
                Ok(Some(new)) => {
                    if cx.update(|cx| is_here(&new, cx)) || get(new, cx).await {
                        return;
                    }
                }
                Err(error) => tracing::warn!(%error, "the hub does not say whether there is a newer app"),
            }
            cx.background_executor().timer(LATER).await;
        }
    });
    cx.set_global(Looks(looks));
}

fn is_here(new: &NewApp, cx: &App) -> bool {
    matches!(cx.global::<NewVersion>(), NewVersion::Here { version, .. } if version.as_ref().is_none_or(|here| *here >= new.release.version))
}

/// False if that should be tried again later.
async fn get(new: NewApp, cx: &mut AsyncApp) -> bool {
    let Some(programs) = programs().filter(|programs| programs.is_possible()) else { return true };
    let version = new.release.version.clone();
    let failed = programs.state().is_some_and(|state| {
        let went_back = matches!(state.step, Step::GoneBack | Step::ProgramsBack | Step::Over);
        went_back && !state.interrupted && state.to == version.to_string()
    });
    let show = |version: NewVersion, cx: &mut App| cx.set_global(version);
    if failed {
        cx.update(|cx| show(NewVersion::Refused { version }, cx));
        return true;
    }
    let coming = |done: f32| NewVersion::Coming { version: version.clone(), done };
    cx.update(|cx| show(coming(0.), cx));
    let (say, mut said) = unbounded_channel();
    let release = new.release.clone();
    let got = cx.update(|cx| {
        online(cx, async move { new.get(&programs.new_programs(), move |done| _ = say.send(done)).await })
    });
    let mut shown = 0.;
    while let Some(done) = said.recv().await {
        if done - shown >= 0.01 {
            shown = done;
            cx.update(|cx| show(coming(done), cx));
        }
    }
    let ready = match got.await {
        Ok(()) => programs.is_ready(VERSION, &version.to_string(), &data(), None).map_err(Into::into),
        Err(error) => Err(error),
    };
    cx.update(|cx| match ready {
        Ok(()) => {
            tracing::info!("Version {version} is here");
            let news = release.news.into_iter().map(Into::into).collect();
            show(NewVersion::Here { version: Some(version), news }, cx);
            use_it_quietly(cx);
            true
        }
        Err(error) => {
            tracing::warn!(%error, "the new version of the app did not arrive");
            show(NewVersion::None, cx);
            false
        }
    })
}

/// Starts the app again with the new version, unless somebody would notice.
fn use_it_quietly(cx: &mut App) {
    let may = |cx: &App| other_windows(cx) == 0 && matches!(cx.global::<NewVersion>(), NewVersion::Here { .. });
    if !may(cx) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(QUIET_FOR).await;
            let is_over = cx.update(|cx| {
                if !may(cx) {
                    return true;
                }
                // What is on the desktop is gone for a moment.
                let is_seen = !cx.windows().is_empty() && unused_for().is_some_and(|time| time < NOBODY_THERE);
                if !is_seen {
                    use_it(cx);
                }
                !is_seen
            });
            if is_over {
                return;
            }
        }
    })
    .detach();
}

/// Closes the app and opens the new version, with the same windows.
pub fn use_it(cx: &mut App) {
    let mut asked = vec![AGAIN.to_owned()];
    if other_windows(cx) == 0 {
        asked.push(QUIET.into());
    }
    let is_picked = matches!(cx.global::<NewVersion>(), NewVersion::Here { version: None, .. });
    // It asks this one to go, which puts everything away first.
    let started = if is_picked { open_choice(&asked) } else { start(&asked) };
    if let Err(error) = started {
        tracing::error!(%error, "the new version could not be started");
    }
}

/// Draws a view again whenever there is something new to say about it.
pub fn on_news<T: 'static>(cx: &mut Context<T>) {
    cx.observe_global::<NewVersion>(|_, cx| cx.notify()).detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_notices_which_version_another_program_picks() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let (old, new, opener) = (at("old.exe"), at("new.exe"), at("opener.exe"));
        fs::write(&old, "").unwrap();
        assert!(!picks_another(&opener, &old), "nothing says what to open");
        let pick = |program: &Path| {
            let current = serde_json::json!({ "app": { "program": program, "environment": {} }, "home": null });
            fs::write(at("current.json"), current.to_string()).unwrap();
        };
        pick(&old);
        assert!(!picks_another(&opener, &old));
        pick(&new);
        assert!(!picks_another(&opener, &old), "the new one isn't there yet");
        fs::write(&new, "").unwrap();
        fs::write(at("changes"), "").unwrap();
        assert!(!picks_another(&opener, &old), "the home may still change");
        fs::remove_file(at("changes")).unwrap();
        assert!(picks_another(&opener, &old));
        assert!(!picks_another(&opener, &new));
    }
}
