//! The ways to TVs and speakers, with devices that speak the real languages and exist only in this program.

use std::time::Duration;

use hub_tv::{
    Button, Can, Ear, Medium, Order, Player, Plays, Says, Secret, State,
    pretend::{self, Pretended},
};
use tokio::{sync::mpsc::UnboundedReceiver, time::timeout};

/// Waits until a device says that it's like this.
async fn until(says: &mut UnboundedReceiver<Says>, is: impl Fn(&State) -> bool) -> State {
    let wait = async {
        loop {
            match says.recv().await.expect("the device is gone") {
                Says::State(state) if is(&state) => return state,
                _ => {}
            }
        }
    };
    timeout(Duration::from_secs(10), wait).await.expect("the device doesn't say that")
}

async fn connect(to: &Pretended, secret: Option<&str>) -> (Player, UnboundedReceiver<Says>) {
    Player::new(to.found.clone(), secret.map(Secret::new), Ear::open().await.unwrap())
}

fn song() -> Medium {
    Medium {
        address: "http://192.168.1.2/song.mp3".into(),
        kind: "audio/mpeg".into(),
        title: "Morning & night".into(),
        picture: None,
    }
}

#[tokio::test]
async fn a_speaker_plays_and_says_what() {
    let speaker = pretend::sonos("Kitchen").await.unwrap();
    let (player, mut says) = connect(&speaker, None).await;
    let first = until(&mut says, |_| true).await;
    assert_eq!((first.volume, first.is_muted, first.plays), (Some(20.), Some(false), Plays::Nothing));
    assert_eq!(first.sources, ["Radio Example", "Quiet evening"]);
    assert!(first.can.contains(&Can::Play) && !first.can.contains(&Can::Pause) && first.is_on.is_none());

    player.order(Order::Show(song())).await.unwrap();
    let playing = until(&mut says, |state| state.plays == Plays::Playing).await;
    assert_eq!(playing.title.as_deref(), Some("Morning & night"));
    assert!(playing.can.contains(&Can::Pause) && playing.can.contains(&Can::Next));
    player.order(Order::Pause).await.unwrap();
    until(&mut says, |state| state.plays == Plays::Paused).await;
    player.order(Order::Volume(33.4)).await.unwrap();
    until(&mut says, |state| state.volume == Some(33.)).await;
    // Somebody turns it up at the speaker, which says so right away.
    speaker.change(|now| now.volume = 50);
    let heard = until(&mut says, |state| state.volume == Some(50.));
    timeout(Duration::from_secs(1), heard).await.expect("it takes too long");

    player.order(Order::Source("Quiet evening".into())).await.unwrap();
    assert_eq!(speaker.now.borrow().address, "x-rincon-queue:RINCON_1#0");
    let wrong = player.order(Order::Source("Loud evening".into())).await;
    assert_eq!(wrong.unwrap_err().to_string(), "Loud evening isn't a favorite in Sonos");
}

#[tokio::test]
async fn a_chromecast_starts_an_app_for_what_it_gets() {
    let stick = pretend::cast("Living room").await.unwrap();
    let (player, mut says) = connect(&stick, None).await;
    let first = until(&mut says, |_| true).await;
    assert_eq!((first.volume, first.app, first.plays), (Some(20.), None, Plays::Nothing));
    assert!(player.order(Order::Pause).await.is_err(), "nothing is playing");

    player.order(Order::Show(song())).await.unwrap();
    let playing = until(&mut says, |state| state.plays == Plays::Playing).await;
    assert_eq!(playing.title.as_deref(), Some("Morning & night"));
    assert_eq!(playing.app.as_deref(), Some("Default Media Receiver"));
    player.order(Order::Pause).await.unwrap();
    until(&mut says, |state| state.plays == Plays::Paused).await;
    player.order(Order::Mute(true)).await.unwrap();
    let muted = until(&mut says, |state| state.is_muted == Some(true)).await;
    assert_eq!(muted.volume, Some(20.), "the volume stays for later");
    player.order(Order::Stop).await.unwrap();
    until(&mut says, |state| state.app.is_none() && state.plays == Plays::Nothing).await;
}

#[tokio::test]
async fn a_tv_asks_first_and_then_hears_every_button() {
    let tv = pretend::samsung("Living room").await.unwrap();
    let (player, mut says) = connect(&tv, None).await;
    let first = until(&mut says, |_| true).await;
    assert!(first.needs_permission && first.is_on == Some(true) && first.buttons.is_empty());
    assert!(player.order(Order::Press(Button::Home)).await.is_err());
    assert!(tv.now.borrow().pressed.is_empty());

    tv.change(|now| now.allows = false);
    assert!(player.order(Order::Ask).await.unwrap_err().to_string().contains("denied"));
    tv.change(|now| now.allows = true);
    player.order(Order::Ask).await.unwrap();
    let wait = async { while !matches!(says.recv().await, Some(Says::Secret(Some(_)))) {} };
    timeout(Duration::from_secs(5), wait).await.expect("it gives no secret");
    let on = until(&mut says, |state| state.can.contains(&Can::App)).await;
    assert_eq!(on.apps, ["Netflix", "Spotify", "YouTube"]);
    assert_eq!((on.volume, on.sources.len()), (Some(20.), 2));
    assert!(!on.needs_permission && on.buttons.contains(&Button::Up));

    for button in [Button::Up, Button::Ok, Button::VolumeUp] {
        player.order(Order::Press(button)).await.unwrap();
    }
    until(&mut says, |state| state.volume == Some(21.)).await;
    player.order(Order::Source("HDMI".into())).await.unwrap();
    player.order(Order::App("Netflix".into())).await.unwrap();
    until(&mut says, |state| state.app.as_deref() == Some("Netflix")).await;
    player.order(Order::Press(Button::Ok)).await.unwrap();
    until(&mut says, |state| state.can.contains(&Can::Type)).await;
    player.order(Order::Type("Ålesund".into())).await.unwrap();
    player.order(Order::Press(Button::Back)).await.unwrap();
    until(&mut says, |state| !state.can.contains(&Can::Type)).await;
    let now = tv.now.borrow().clone();
    assert_eq!(now.pressed, ["KEY_UP", "KEY_ENTER", "KEY_VOLUP", "KEY_HDMI", "KEY_ENTER", "KEY_RETURN"]);
    assert_eq!(now.typed.as_deref(), Some("Ålesund"));
}

#[tokio::test]
async fn a_tv_turns_off_and_on() {
    let tv = pretend::samsung("Living room").await.unwrap();
    let (player, mut says) = connect(&tv, Some("40213377")).await;
    until(&mut says, |state| state.is_on == Some(true) && !state.buttons.is_empty()).await;
    // It's on already, and the button would turn it off.
    player.order(Order::On).await.unwrap();
    assert!(tv.now.borrow().is_on);
    player.order(Order::Off).await.unwrap();
    let off = until(&mut says, |state| state.is_on == Some(false)).await;
    assert_eq!((off.can, off.buttons), (vec![Can::On], vec![]));
    player.order(Order::Off).await.unwrap();
    assert!(!tv.now.borrow().is_on);
    assert_eq!(player.order(Order::Press(Button::Up)).await.unwrap_err().to_string(), "The TV is off");
    player.order(Order::On).await.unwrap();
    until(&mut says, |state| state.is_on == Some(true) && !state.buttons.is_empty()).await;
    assert!(tv.now.borrow().is_on);

    // Whoever opens an app doesn't have to turn it on first.
    player.order(Order::Off).await.unwrap();
    until(&mut says, |state| state.is_on == Some(false)).await;
    player.order(Order::App("YouTube".into())).await.unwrap();
    let on = until(&mut says, |state| state.app.is_some()).await;
    assert_eq!((on.is_on, on.app.as_deref()), (Some(true), Some("YouTube")));
}

#[tokio::test]
async fn a_scene_turns_a_tv_on_and_sets_its_volume() {
    let tv = pretend::samsung("Living room").await.unwrap();
    tv.change(|now| (now.is_on, now.is_ready) = (false, false));
    let (player, mut says) = connect(&tv, Some("40213377")).await;
    until(&mut says, |state| state.is_on == Some(false)).await;
    // Nobody waits for one before the next, and the TV takes a while until it can do the last one.
    let all = [Order::On, Order::App("Netflix".into()), Order::Volume(12.)].map(|order| player.order(order));
    let ready = async {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        tv.change(|now| now.is_ready = true);
    };
    let (did, ()) = tokio::join!(futures::future::join_all(all), ready);
    assert_eq!(did, [Ok(()), Ok(()), Ok(())]);
    let now = tv.now.borrow().clone();
    assert_eq!((now.is_on, now.app.as_deref(), now.volume), (true, Some("Netflix"), 12));
}

#[tokio::test]
async fn one_that_is_gone_comes_back() {
    let stick = pretend::cast("Living room").await.unwrap();
    let (player, mut says) = connect(&stick, None).await;
    until(&mut says, |_| true).await;
    drop(stick);
    let gone = async { while !matches!(says.recv().await, Some(Says::Gone(_))) {} };
    timeout(Duration::from_secs(5), gone).await.expect("nobody notices it");
    let other = pretend::cast("Living room").await.unwrap();
    player.is_at(other.found.clone());
    other.change(|now| now.volume = 70);
    let wait = until(&mut says, |state| state.volume == Some(70.));
    timeout(Duration::from_secs(20), wait).await.expect("it isn't found again");
}
