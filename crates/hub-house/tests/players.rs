//! TVs and speakers in the smart home. They speak their real languages and exist only in this program.

use std::{path::Path, time::Duration};

use hub_house::SmartHome;
use hub_house_line::{Cover, Medium, Row};
use hub_protocol::house::{AskGraph, Command, ContactState, DeviceKind, Later, CODE, PAIR, PRESS, TYPE};
use hub_tv::{
    Around,
    pretend::{self, Pretended},
};
use jiff::Timestamp;
use tokio::{sync::watch, task::JoinHandle, time::timeout};
use uuid::Uuid;

struct Home {
    home: SmartHome,
    around: watch::Sender<Around>,
    live: JoinHandle<()>,
}

fn around(all: &[&Pretended]) -> Around {
    all.iter().map(|one| (one.found.id.clone(), one.found.clone())).collect()
}

impl Home {
    fn open(folder: &Path, now: Around) -> Self {
        let home = SmartHome::open(folder).unwrap();
        let (around, seen) = watch::channel(now);
        let own = home.clone();
        let live = tokio::spawn(async move { own.live_with_players(seen).await });
        Self { home, around, live }
    }

    fn dismissed(&self) -> Vec<bool> {
        self.home.nearby(false).into_iter().map(|one| one.dismissed).collect()
    }

    fn nearby(&self) -> Vec<String> {
        self.home.nearby(false).into_iter().map(|one| one.name).collect()
    }

    /// Waits until one is like this.
    async fn until(&self, name: &str, wanted: impl Fn(&Row) -> bool) -> Row {
        let (_, mut news) = self.home.follow();
        let wait = async {
            loop {
                if let Some(row) = self.home.follow().0.into_iter().find(|row| row.name == name && wanted(row)) {
                    return row;
                }
                let _ = news.recv().await;
            }
        };
        timeout(Duration::from_secs(20), wait).await.expect("nothing came")
    }

    async fn tell(&self, row: &Row, command: Command) -> Result<(), String> {
        self.home.order(&row.key, &command).await.map_err(|error| error.to_string())
    }

    /// Stops all of it, so that the same folder can be opened again.
    async fn close(self) {
        self.live.abort();
        let _ = self.live.await;
        self.home.keep();
        drop(self.home);
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

async fn soon(is_it: impl Fn() -> bool) {
    let wait = async {
        while !is_it() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(Duration::from_secs(10), wait).await.expect("it doesn't happen");
}

fn inside(row: &Row) -> Uuid {
    row.details.inside.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tv_is_added_used_and_removed() {
    let folder = tempfile::tempdir().unwrap();
    let (tv, speaker) = (pretend::samsung("Living room TV").await.unwrap(), pretend::sonos("Kitchen").await.unwrap());
    let home = Home::open(folder.path(), around(&[&tv, &speaker]));
    soon(|| home.nearby().len() == 2).await;
    assert_eq!(home.nearby(), ["Living room TV", "Kitchen"]);
    let asks: Vec<bool> = home.home.nearby(false).into_iter().map(|one| one.asks).collect();
    assert_eq!(asks, [true, false], "only the TV has to be allowed on its screen");

    // Nobody has to be told about the TV over and over again.
    home.home.dismiss_nearby(&tv.found.id, true).unwrap();
    assert_eq!(home.dismissed(), [true, false], "it can still be added");

    // Somebody in front of it allows it.
    let added = home.home.add_nearby(&tv.found.id).unwrap();
    assert_eq!(home.nearby(), ["Kitchen"]);
    assert_eq!(home.home.add_nearby(&tv.found.id).unwrap(), added, "it is added only once");
    let row = home.until("Living room TV", |row| row.can.iter().any(|can| can == "app")).await;
    assert_eq!((inside(&row), row.kind, row.what.as_deref()), (added.inside, DeviceKind::Media, Some("tv")));
    assert_eq!((row.state.as_deref(), row.is_on, row.level), (Some("on"), Some(true), Some(20.)));
    assert!(!row.details.needs_permission && !row.can.iter().any(|can| can == PAIR));
    assert!(row.details.buttons.iter().any(|button| button == "up"));

    home.tell(&row, Command::to("level", 31)).await.unwrap();
    home.until("Living room TV", |row| row.level == Some(31.)).await;
    home.tell(&row, Command::to(PRESS, "up")).await.unwrap();
    soon(|| tv.now.borrow().pressed.contains(&"KEY_UP".to_owned())).await;
    home.tell(&row, Command::to("app", "Netflix")).await.unwrap();
    home.until("Living room TV", |row| row.details.app.as_deref() == Some("Netflix")).await;
    assert!(home.tell(&row, Command::to(PRESS, "jump")).await.is_err());

    // Nobody reads in the history what somebody has pressed or typed.
    let look = home.home.look(added.inside).unwrap();
    let happened: Vec<_> = look.happened.iter().map(|one| one.name.as_str()).collect();
    assert!(!happened.is_empty() && !happened.iter().any(|name| name.to_lowercase().contains("press")), "{happened:?}");
    assert_eq!(look.contact.state, ContactState::Connected);
    let facts: Vec<_> = look.about.iter().map(|fact| fact.value.as_str()).collect();
    assert_eq!(facts[..2], ["Samsung", "QX65"]);
    let values: Vec<_> = look.values.iter().map(|value| value.name.as_str()).collect();
    assert_eq!(values, ["On", "Volume", "App"]);

    // It goes off, keeps what it can do, and can be turned on without its remote control.
    home.tell(&row, Command::new("off")).await.unwrap();
    let off = home.until("Living room TV", |row| row.state.as_deref() == Some("off")).await;
    assert_eq!((off.is_on, off.reachable, off.level, off.can.clone()), (Some(false), true, Some(31.), row.can.clone()));
    home.tell(&row, Command::new("on")).await.unwrap();
    home.until("Living room TV", |row| row.is_on == Some(true)).await;

    // Like any other device, it can do something later and have another name.
    let at = Timestamp::now() + jiff::SignedDuration::from_hours(1);
    home.tell(&row, Command::new("off").later(at)).await.unwrap();
    home.home.rename(&row.key, "Big TV").unwrap();
    let row = home.until("Big TV", |_| true).await;
    let planned: Vec<&Later> = row.details.later.iter().collect();
    assert_eq!(planned.iter().map(|plan| plan.command.name.as_str()).collect::<Vec<_>>(), ["off"]);
    home.home.rename(&row.key, "").unwrap();
    home.until("Living room TV", |_| true).await;
    home.home.rename(&row.key, "Big TV").unwrap();

    // After a restart, it's still there and isn't asked on its screen again.
    home.close().await;
    tv.change(|now| now.allows = false);
    let home = Home::open(folder.path(), around(&[&speaker]));
    let row = home.until("Big TV", |row| row.reachable).await;
    assert_eq!((row.is_on, row.details.needs_permission, inside(&row)), (Some(true), false, added.inside));
    let ask = AskGraph { key: "is_on".into(), from: Timestamp::MIN, to: Timestamp::now(), columns: 10 };
    let ask = AskGraph { from: ask.to - jiff::SignedDuration::from_mins(5), ..ask };
    let graph = home.home.graph(added.inside, &ask).unwrap();
    assert!(graph.moments.len() >= 3, "{:?}", graph.moments);

    let refused = home.home.invite(added.inside).await.unwrap_err();
    assert_eq!(refused.to_string(), "Only a Matter device can do this");
    home.home.remove(added.inside).await.unwrap();
    assert!(home.home.follow().0.iter().all(|row| row.name != "Big TV"));
    home.around.send_replace(around(&[&tv, &speaker]));
    soon(|| home.nearby().len() == 2).await;
    assert_eq!(home.dismissed(), [true, false], "nobody removes one to be asked about it again");
    // Without what it gave before, it asks again. This time, nobody is there to allow it.
    home.home.add_nearby(&tv.found.id).unwrap();
    let row = home.until("Living room TV", |row| row.details.needs_permission).await;
    assert!(row.can.iter().any(|can| can == PAIR) && row.reachable);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tv_shows_a_photo_of_the_hub() {
    let folder = tempfile::tempdir().unwrap();
    let (tv, speaker) = (pretend::samsung("Living room TV").await.unwrap(), pretend::sonos("Kitchen").await.unwrap());
    let home = Home::open(folder.path(), around(&[&tv, &speaker]));
    soon(|| home.nearby().len() == 2).await;
    for one in [&tv, &speaker] {
        home.home.add_nearby(&one.found.id).unwrap();
    }
    let speaker = home.until("Kitchen", |row| !row.details.plays.is_empty()).await;
    assert_eq!(speaker.details.plays, ["audio"]);
    let row = home.until("Living room TV", |row| !row.details.plays.is_empty()).await;
    assert_eq!(row.details.plays, ["image", "video", "audio"]);
    home.tell(&row, Command::new("off")).await.unwrap();
    let off = home.until("Living room TV", |row| row.state.as_deref() == Some("off")).await;
    assert_eq!(off.details.plays, row.details.plays);

    // It goes on for that, and hears where this computer is.
    let (path, kind) = ("/key/photo.jpg".into(), "image/jpeg".into());
    let photo = Medium { port: 1234, path, kind, title: String::new() };
    home.home.play(inside(&row), Some(photo)).await.unwrap();
    assert!(tv.now.borrow().is_on);
    assert_eq!(tv.now.borrow().address, "http://127.0.0.1:1234/key/photo.jpg");
    home.until("Living room TV", |row| row.state.as_deref() == Some("playing")).await;
    home.home.play(inside(&row), None).await.unwrap();
    home.until("Living room TV", |row| row.state.as_deref() == Some("on")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_speaker_has_the_cover_of_what_it_plays() {
    let folder = tempfile::tempdir().unwrap();
    let speaker = pretend::sonos("Kitchen").await.unwrap();
    let home = Home::open(folder.path(), around(&[&speaker]));
    soon(|| home.nearby().len() == 1).await;
    home.home.add_nearby(&speaker.found.id).unwrap();
    home.until("Kitchen", |row| row.reachable).await;
    let play = |title: &str| speaker.change(|now| (now.title, now.plays) = (title.into(), "PLAYING".into()));
    play("Clair de lune");
    let first = home.until("Kitchen", |row| row.details.cover.is_some()).await;
    let cover = first.details.cover.unwrap();
    let Cover::File(file) = home.home.cover(inside(&first), cover).await.unwrap() else { panic!("It's on the speaker") };
    // The beginning of every JPEG file.
    assert!(file.starts_with("/9j/"));

    play("La mer");
    home.until("Kitchen", |row| row.details.cover.is_some_and(|other| other != cover)).await;
    assert!(home.home.cover(inside(&first), cover).await.is_err(), "it plays something else");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chromecast_with_google_tv_gets_a_remote_control() {
    let folder = tempfile::tempdir().unwrap();
    let (mut tv, cast) = (pretend::android("Cinema").await.unwrap(), pretend::cast("Cinema").await.unwrap());
    (tv.found.also, tv.found.cast) = (vec![cast.found.id.clone()], Some(cast.found.address));
    let home = Home::open(folder.path(), around(&[&cast]));
    soon(|| home.nearby().len() == 1).await;
    let added = home.home.add_nearby(&cast.found.id).unwrap();
    let row = home.until("Cinema", |row| !row.details.plays.is_empty()).await;
    assert!(!row.details.needs_permission && !row.can.iter().any(|can| can == PRESS));

    // It says only now that it has a remote control as well. It stays the same device, and goes on working meanwhile.
    home.around.send_replace(around(&[&tv]));
    let row = home.until("Cinema", |row| row.details.needs_code).await;
    assert_eq!((inside(&row), home.nearby().len()), (added.inside, 0));
    let row = home.until("Cinema", |row| row.details.needs_code && !row.details.plays.is_empty()).await;
    assert!(row.reachable && !row.details.shows_code && !row.can.iter().any(|can| can == CODE));
    home.tell(&row, Command::new(PAIR)).await.unwrap();
    let row = home.until("Cinema", |row| row.details.shows_code).await;
    let code = tv.now.borrow().code.clone().unwrap();
    home.tell(&row, Command::to(CODE, code)).await.unwrap();
    let row = home.until("Cinema", |row| !row.details.buttons.is_empty()).await;
    assert!(!row.details.needs_permission && !row.details.needs_code && !row.details.shows_code);
    home.tell(&row, Command::to(PRESS, "up")).await.unwrap();
    soon(|| tv.now.borrow().pressed == ["19"]).await;
}

#[test]
fn automations_know_all_buttons() {
    let kinds = include_str!("../../../packages/home/src/kinds.ts");
    let known = kinds.split_once("export type RemoteButton =").unwrap().1.split_once(';').unwrap().0;
    let known: Vec<&str> = known.split('"').skip(1).step_by(2).collect();
    let buttons: Vec<&str> = hub_tv::Button::ALL.iter().map(|button| button.name()).collect();
    assert_eq!(known, buttons);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_speaker_that_is_gone_comes_back_at_another_address() {
    let folder = tempfile::tempdir().unwrap();
    let speaker = pretend::sonos("Kitchen").await.unwrap();
    let home = Home::open(folder.path(), around(&[&speaker]));
    soon(|| home.nearby().len() == 1).await;
    home.home.add_nearby(&speaker.found.id).unwrap();
    let row = home.until("Kitchen", |row| row.reachable).await;
    assert_eq!((row.state.as_deref(), row.is_on, row.what.as_deref()), (Some("paused"), Some(false), Some("speaker")));
    assert_eq!(row.details.modes, ["Radio Example", "Quiet evening"]);
    home.tell(&row, Command::to("mode", "Quiet evening")).await.unwrap();
    home.tell(&row, Command::to("mute", true)).await.unwrap();
    home.until("Kitchen", |row| row.details.is_muted == Some(true)).await;
    assert!(home.tell(&row, Command::to(TYPE, "Hello")).await.is_err(), "it has nothing to type on");

    drop(speaker);
    let gone = home.until("Kitchen", |row| !row.reachable).await;
    assert_eq!(gone.can, row.can);
    let look = home.home.look(inside(&row)).unwrap();
    assert_eq!(look.contact.state, ContactState::Silent);

    let speaker = pretend::sonos("Kitchen").await.unwrap();
    home.around.send_replace(around(&[&speaker]));
    home.until("Kitchen", |row| row.reachable).await;
    assert!(home.nearby().is_empty(), "it is the same one");
}
