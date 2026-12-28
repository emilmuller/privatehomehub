//! A second home on the same computer, whose family are friends of the first one: Kari, who owns the hub, Nils, and
//! their daughter Ida. Both homes are connected, and nothing of that leaves the computer.

use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::Context;
use hub_client::{
    Hub as Known, Session, SignUp,
    protocol::{
        Audience, FRIENDS_HOME_PORT, HubLink, NewAlbum, NewFolder, TEST_HOME_PORT,
        ai::{Answer, Content, NewConversation, NewMessage},
        calendar::CalendarContent,
        homes::{ALBUMS, Access, CALENDARS, FILES, SCREENS},
    },
};
use hub_colors::Hue;
use hub_server::{Config, Hub};
use uuid::Uuid;

use crate::{
    calendar, chats, children,
    family::{form, invite, sign_in},
    fork, newer, posts, pretend_ai, projects,
};

/// Next to the first one, wherever that is, so that several pairs of homes can run at the same time.
pub fn address(first: SocketAddr) -> SocketAddr {
    SocketAddr::new(first.ip(), first.port() + FRIENDS_HOME_PORT - TEST_HOME_PORT)
}

/// Starts it, and connects it with the home of `first` when somebody moves in.
pub async fn start(first: &Config, address: SocketAddr, data: &Path, is_fork: bool) -> anyhow::Result<Hub> {
    let mut config = first.clone();
    config.between_homes = is_fork.then_some(fork::between_homes);
    let hub_data = data.join("friends");
    config.data = Some(hub_data.clone());
    config.listen = self::address(address);
    config.apps_listen.set_port(first.apps_listen.port() + 1);
    config.web_listen.set_port(first.web_listen.port() + 1);
    config.database_url = None;
    config.postgres_programs = config.postgres_programs.or_else(|| programs(&data.join("postgres/programs")));
    config.models.get_or_insert_with(|| data.join("models"));
    // It is there to be connected with, not to be lived in.
    (config.no_photo_search, config.no_photo_reading, config.no_transcription) = (true, true, true);
    config.no_search_model = true;
    let hub = Hub::start(&config).await?;
    if let Some(link) = &hub.setup_link {
        tracing::info!("Friends move in next door");
        let bob = sign_in(address, "bob").await?;
        move_in(link, &bob, address, data, is_fork).await?;
        bob.sign_out().await?;
        newer::has_everything(&hub_data)?;
    } else if let Err(error) = newer::bring_friends(hub.address, address, &hub_data).await {
        tracing::warn!("What is new cannot be tried with the friends: {error:#}");
    }
    Ok(hub)
}

/// Photos of the first home look good at a cabin too.
const CABIN: [&str; 10] = [
    "IMG_4324.jpg",
    "IMG_4326.jpg",
    "IMG_4329.jpg",
    "IMG_4331.jpg",
    "IMG_4334.jpg",
    "IMG_4336.jpg",
    "IMG_4347.jpg",
    "IMG_4349.jpg",
    "IMG_4350.jpg",
    "VID_0109.mp4",
];

/// An album in each direction.
async fn share_photos(kari: &Session, bob: &Session, bobs_home: Uuid, samples: &Path) -> anyhow::Result<()> {
    let cabin = kari.create_album(&NewAlbum { space: Audience::Home, name: "At the cabin".into() }).await?;
    for name in CABIN.map(|name| samples.join(name)).iter().filter(|path| path.is_file()) {
        let photo = kari.upload(name, Audience::Home, None, |_| {}).await?;
        kari.add_to_album(cabin.id, photo.id).await?;
    }
    kari.share_with_home(ALBUMS, &cabin.id.to_string(), bobs_home, Access::Edit).await?;
    let trip = bob.albums().await?.into_iter().find(|album| album.name == "Road trip to the mountains");
    let karis_home = bob.homes().await?.homes.first().map(|home| home.id);
    if let (Some(trip), Some(home)) = (trip, karis_home) {
        bob.share_with_home(ALBUMS, &trip.id.to_string(), home, Access::Read).await?;
    }
    Ok(())
}

/// When the cabin is taken, which both homes write down, and what one has to know there. In the other direction, when
/// there is football.
async fn share_plans(kari: &Session, bob: &Session, bobs_home: Uuid, data: &Path) -> anyhow::Result<()> {
    let cabin =
        calendar::add(kari, Audience::Home, "Cabin bookings", Hue::Green, Some("🏡"), CalendarContent::Events).await?;
    calendar::plan(kari, cabin, BOOKINGS).await?;
    kari.share_with_home(CALENDARS, &cabin.to_string(), bobs_home, Access::Edit).await?;

    let scratch = data.join("cabin");
    fs::create_dir_all(&scratch)?;
    let folder =
        |parent, name: &str| NewFolder { space: Audience::Home, parent, name: name.into(), keep_out_of_photos: false };
    let guide = kari.create_folder(&folder(None, "Cabin guide")).await?.id;
    let trips = kari.create_folder(&folder(Some(guide), "Trips nearby")).await?.id;
    for (parent, name, text) in
        [(guide, "Arriving.md", ARRIVING), (guide, "Before you leave.md", LEAVING), (trips, "To the lake.md", LAKE)]
    {
        let path = scratch.join(name);
        fs::write(&path, text)?;
        kari.upload(&path, Audience::Home, Some(parent), |_| {}).await?;
    }
    fs::remove_dir_all(&scratch)?;
    kari.share_with_home(FILES, &guide.to_string(), bobs_home, Access::Edit).await?;

    let page = ask_for_page(kari).await?;
    kari.share_with_home(SCREENS, &page.to_string(), bobs_home, Access::Edit).await?;

    let kids = calendar::named(bob, "Kids").await?;
    if let Some(home) = bob.homes().await?.homes.first() {
        bob.share_with_home(CALENDARS, &kids.to_string(), home.id, Access::Busy).await?;
    }
    Ok(())
}

/// Their assistant builds it, and asks before others at home see it.
async fn ask_for_page(kari: &Session) -> anyhow::Result<Uuid> {
    let ai = kari.ai();
    let words = Content::Text { text: "Make a page for our game nights".into() };
    let message = NewMessage { content: vec![words], ..NewMessage::default() };
    let conversation = ai.begin(NewConversation::default(), message).await?.conversation.id;
    loop {
        projects::wait(kari, conversation).await?;
        let calls = ai.conversation(conversation).await?.calls;
        let Some(asks) = calls.iter().find(|call| call.waits_for.is_some()) else { break };
        ai.answer(asks.id, &Answer::AllowInConversation).await?;
    }
    let page = kari.screens().await?.into_iter().find(|screen| screen.name == "Game nights");
    Ok(page.context("the assistant of the friends built no page")?.id)
}

const BOOKINGS: calendar::Plans =
    &[(0, "Hansens at the cabin from Friday to Sunday"), (2, "Bergs at the cabin from Friday to Sunday")];
const ARRIVING: &str =
    "# Arriving\n\nThe key is in the shed, behind the paint. Turn on the water first, then the power.\n";
const LEAVING: &str = "# Before you leave\n\n- Empty the fridge\n- Turn off the water\n- Take the rubbish with you\n";
const LAKE: &str = "# To the lake\n\nTwenty minutes, left at the big pine. The boat is for everyone.\n";

/// What the first home has downloaded already.
pub fn programs(folder: &Path) -> Option<PathBuf> {
    let versions = fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path());
    versions.into_iter().find(|version| version.join("bin").is_dir())
}

async fn move_in(
    link: &HubLink,
    bob: &Session,
    bobs_hub: SocketAddr,
    data: &Path,
    is_fork: bool,
) -> anyhow::Result<()> {
    let hub = Known::from_link(link).await?;
    let first = SignUp { hub_name: Some("The Hansens".into()), ..form("kari", "Kari Hansen") };
    let kari = hub.sign_up(link, first).await?;
    pretend_ai::connect(&kari, bobs_hub).await?;
    let nils = invite(&hub, &kari, "nils", "Nils Hansen", false).await?;
    let ida = kari.add_person("Ida Hansen").await?;
    let (kari_is, nils_is) = (kari.me().await?.person.id, nils.me().await?.person.id);
    for (session, person, picture) in [(&kari, kari_is, "IMG_4236.jpg"), (&nils, nils_is, "IMG_4241.jpg")] {
        // Without internet there are none, and everything else works.
        if let Ok(picture) = fs::read(data.join("samples").join(picture)) {
            session.choose_picture(person, picture).await?;
        }
    }
    let invitation = bob.invite_home(vec![bob.me().await?.person.id]).await?;
    let home = kari.connect_home(invitation.link, vec![kari_is, ida.id]).await?;
    nils.let_find(home.id, nils_is, true).await.context("Nils cannot be found")?;
    chats::with_friends(bob, &kari, &nils, data, is_fork).await?;
    share_photos(&kari, bob, home.id, &data.join("samples")).await.context("the friends could not share photos")?;
    share_plans(&kari, bob, home.id, data).await.context("the friends could not share their plans")?;
    posts::between_friends(bob, &kari, &nils).await.context("the friends could not write posts")?;
    let (emma, rose) = (sign_in(bobs_hub, "emma").await?, sign_in(bobs_hub, "rose").await?);
    children::ask(&emma, bob, &rose, &nils, data).await.context("Emma could not ask for permission")?;
    emma.sign_out().await?;
    rose.sign_out().await?;
    kari.sign_out().await?;
    nils.sign_out().await?;
    Ok(())
}
