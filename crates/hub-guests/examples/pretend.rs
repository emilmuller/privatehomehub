//! A meeting with a pretend family, for working on the page without a hub and an app. It needs a relay on this computer
//! (`cargo install iroh-relay --features server`, then `iroh-relay --dev`), and ffmpeg for the pictures:
//!
//!     cargo run -p hub-guests --example pretend
//!
//! It prints a link that works in every browser on this computer. Guests are let in after a moment. Those with "no" in
//! their name are not, and those with "wait" have to wait.
//!
//!     cargo run -p hub-guests --example pretend -- some/folder
//!
//! also keeps what guests show there, as Anna gets it, for `ffplay`. She looks at the large and the small picture in turn.

use std::{
    collections::HashMap,
    f32::consts::TAU,
    fs::File,
    io::Write,
    net::{IpAddr, Ipv4Addr},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use axum::Router;
use hub_call::{
    budget::Showing,
    keys::{CallKey, Kind, Part, new_part},
    talk::{Event, Picture, Talk},
};
use hub_guests::{Guests, Setup, Works};
use hub_line::relay::Wish;
use hub_meet::{
    Keys, Link,
    link::new_secret,
    talk::{Card, Gives, Person, Room, Visitor},
};
use hub_protocol::{
    HubKey,
    chats::Address,
    meet::{Decision, GuestStage},
};
use hub_reach::Relays;
use hub_relay::{Calls, Joining};
use hub_sockets::Sockets;
use hub_sound::{FRAME, RATE, SILENCE};
use hub_video::Coding;
use jiff::Timestamp;
use tokio::{sync::mpsc::unbounded_channel, time::sleep};
use tower_http::services::ServeDir;
use uuid::Uuid;

const PAGE: &str = "http://localhost:4180/";
const RELAY: &str = "http://127.0.0.1:3340/";
const PICTURES: u32 = 30;
/// Name, how high the voice is, and what the camera shows.
const FAMILY: [(&str, f32, &str); 2] = [
    ("Anna", 330., "gradients=s=1280x720:c0=0x274060:c1=0x5899e2:x0=200:y0=100:x1=1100:y1=650:speed=0.02"),
    ("Tom", 220., "gradients=s=1280x720:c0=0x3d2645:c1=0xf08a4b:x0=1100:y0=80:x1=100:y1=700:speed=0.02"),
];

fn here() -> Vec<IpAddr> {
    vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]
}

/// Ten seconds of a camera, as pictures of H.264.
fn film(what: &str) -> Vec<Vec<u8>> {
    let filmed = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i", &format!("{what}:r={PICTURES}"), "-t", "10"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-b:v", "900k", "-pix_fmt", "yuv420p"])
        .args(["-x264-params", "keyint=30:bframes=0:aud=1:repeat-headers=1", "-f", "h264", "-"])
        .stderr(Stdio::inherit())
        .output();
    let film = filmed.map(|output| output.stdout).unwrap_or_default();
    // Every picture begins with a mark of its own.
    let starts: Vec<usize> = (0..film.len()).filter(|at| film[*at..].starts_with(&[0, 0, 0, 1, 9])).collect();
    let ends = starts.iter().skip(1).copied().chain([film.len()]);
    starts.iter().zip(ends).map(|(start, end)| film[*start..end].to_vec()).collect()
}

fn is_whole(picture: &[u8]) -> bool {
    picture.windows(4).any(|it| it[..3] == [0, 0, 1] && it[3] & 0x1f == 5)
}

/// Keeps what guests show. Pictures of one stream after the other, or a line that says why not.
struct Album {
    folder: PathBuf,
    films: HashMap<(u16, Kind), File>,
    newest: Duration,
}

impl Album {
    fn add(&mut self, seat: u16, kind: Kind, picture: &Picture) {
        let film = self.films.entry((seat, kind)).or_insert_with(|| {
            println!("Seat {seat} shows the first {kind:?} at {:?}", picture.at);
            File::create(self.folder.join(format!("{seat}-{kind:?}.h264"))).unwrap()
        });
        assert_eq!(picture.coding, Coding::H264);
        film.write_all(&picture.data).unwrap();
        // The app leaves these out, so that time never goes back when it draws the other size.
        if kind != Kind::Screen && picture.at < self.newest {
            println!("Seat {seat} shows {kind:?} from {:?} ago", self.newest - picture.at);
        }
        if kind != Kind::Screen {
            self.newest = self.newest.max(picture.at);
        }
    }
}

/// How high Anna draws others, in turn.
const HEIGHTS: [u32; 2] = [720, 90];
const EACH: Duration = Duration::from_secs(4);

/// Somebody of the family who is in the call until the program ends.
#[expect(clippy::too_many_arguments, reason = "all of it is about one person")]
fn join(
    calls: Calls,
    chat: Uuid,
    part: Part,
    key: [u8; 32],
    pitch: f32,
    camera: &str,
    family: &[Part],
    mut album: Option<Album>,
) {
    let film = film(camera);
    let (arrive, arrived) = mpsc::channel();
    let sockets = Sockets::open(Some(&here()), move |from, to, data| arrive.send((from, to, data)).is_ok());
    let start = Instant::now();
    let mut talk = Talk::new(start, part, CallKey::new(1, key), &sockets.places(), true).unwrap();
    talk.show(Showing { camera: 2_000_000, ..Showing::default() });
    let terms = serde_json::to_value(talk.terms()).unwrap();
    let who = Address { home: HubKey([1; 32]), account: Uuid::new_v4() };
    let joining = Joining { chat, call: chat, video: true, who, device: Uuid::new_v4(), part, terms };
    let joined = tokio::runtime::Handle::current().block_on(calls.join(joining)).unwrap();
    talk.agree_with_hub(&serde_json::from_value(joined.terms).unwrap()).unwrap();
    talk.tick(start).unwrap();
    let (mut said, mut shown, mut at, mut whole, mut until) = (0u32, 0u32, 0, true, start);
    loop {
        let (next_sound, next_picture) =
            (start + Duration::from_millis(10) * said, start + Duration::from_secs(1) * shown / PICTURES);
        let wait = until.min(next_sound).min(next_picture).saturating_duration_since(Instant::now());
        if let Ok((from, to, data)) = arrived.recv_timeout(wait) {
            _ = talk.arrived(Instant::now(), from, to, &data);
        }
        let now = Instant::now();
        if now >= until {
            talk.tick(now).unwrap();
        }
        if album.is_some() {
            let height = HEIGHTS[(now - start).as_secs() as usize / EACH.as_secs() as usize % HEIGHTS.len()];
            let guests = talk.others().filter(|(_, part)| !family.contains(part)).map(|(seat, _)| seat);
            let guests: Vec<u16> = guests.collect();
            let cameras = guests.iter().map(|seat| (*seat, height)).collect();
            talk.wish(Wish { cameras, screens: guests });
        }
        if now >= next_sound {
            // Hums a little, now and then.
            let time = said as f32 / 100.;
            let loud = if (time * 0.2 + pitch).rem_euclid(1.) < 0.3 { 0.06 * (time * 9.).sin().abs() } else { 0. };
            let mut sound = SILENCE;
            for (n, x) in sound.iter_mut().enumerate() {
                *x = ((said as usize * FRAME + n) as f32 / RATE as f32 * pitch * TAU).sin() * loud;
            }
            _ = talk.say(now, &sound);
            _ = talk.hear();
            said += 1;
        }
        if now >= next_picture {
            shown += 1;
            if !film.is_empty() && talk.has_room(now, Kind::Camera) {
                if whole {
                    at = (at..at + film.len()).find(|at| is_whole(&film[at % film.len()])).unwrap_or(0);
                }
                let data = film[at % film.len()].clone();
                let back = u8::from(!is_whole(&data));
                _ = talk.picture(now, Kind::Camera, Picture { at: now - start, back, coding: Coding::H264, data });
                (at, whole) = (at + 1, false);
            }
        }
        loop {
            match talk.step(now).unwrap() {
                Event::Wait(next) => break until = next,
                Event::Transmit { from, to, data } => sockets.send(from, to, &data),
                Event::WholeWanted(Kind::Camera) => whole = true,
                Event::Picture(seat, kind, picture, _) => {
                    if let Some(album) = &mut album {
                        album.add(seat, kind, &picture);
                    }
                }
                _ => {}
            }
        }
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter("hub_guests=debug,hub_line=debug,hub_relay=debug,str0m=warn").init();
    let (chat, title) = (Uuid::new_v4(), "Summer trip");
    let (changed, mut calls_changed) = unbounded_channel();
    let calls = Calls::start(changed, Some(here())).unwrap();
    let (changed, mut guests_changed) = unbounded_channel();
    let setup = Setup {
        secret: [5; 32],
        chosen: Relays::Own(vec![RELAY.into()]).into(),
        public: Vec::new(),
        servers: Vec::new(),
        calls: calls.clone(),
        changed,
    };
    let guests = Guests::start(setup);
    let link = Link { secret: new_secret(), door: guests.key(), relay: RELAY.into() };
    let Keys { id, door, room } = link.keys();
    let card = Card { title: title.into(), host: "Anna".into() }.seal(&room);
    let now = Timestamp::now().as_second();
    guests.keep(vec![hub_guests::Link {
        id,
        chat,
        key: door,
        card,
        relay: RELAY.into(),
        works: Works::Until(now + 86_400),
    }]);

    let key = [9; 32];
    let mut folder = std::env::args_os().nth(1).map(PathBuf::from);
    let parts = FAMILY.map(|_| new_part());
    let mut own = parts.into_iter();
    let family = FAMILY.map(|(name, pitch, camera)| {
        let (calls, part) = (calls.clone(), own.next().expect("everybody has one"));
        let album = folder.take().map(|folder| Album { folder, films: HashMap::new(), newest: Duration::ZERO });
        tokio::task::spawn_blocking(move || join(calls, chat, part, key, pitch, camera, &parts, album));
        let gives = Gives { voice: true, camera: true, screen: false };
        Person { part: part.to_vec().into(), name: name.into(), who: Uuid::new_v4(), is_guest: false, gives }
    });

    let page = ServeDir::new(concat!(env!("CARGO_MANIFEST_DIR"), "/page"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:4180").await.unwrap();
    tokio::spawn(async move { axum::serve(listener, Router::new().fallback_service(page)).await });
    println!("{}", link.write(PAGE));

    // What the app does for the family.
    let mut told: HashMap<Uuid, Room> = HashMap::new();
    loop {
        tokio::select! {
            _ = calls_changed.recv() => guests.look_at_calls(&calls.going().await),
            _ = guests_changed.recv() => {}
        }
        let here: Vec<_> = guests.of(chat);
        let visitors: Vec<(Uuid, GuestStage, Visitor)> = here
            .iter()
            .filter_map(|guest| Some((guest.id, guest.stage, Visitor::open(&room, guest.id, &guest.visitor).ok()?)))
            .collect();
        let mut people = family.to_vec();
        people.extend(visitors.iter().filter(|(_, stage, _)| *stage == GuestStage::Admitted).filter_map(
            |(guest, _, visitor)| {
                let Visitor { name, part, gives, .. } = visitor.clone();
                Some(Person { part: part?, name, who: *guest, is_guest: true, gives })
            },
        ));
        for (guest, stage, visitor) in visitors {
            match stage {
                GuestStage::Waiting if visitor.name.contains("wait") => {}
                GuestStage::Waiting => {
                    let decision = if visitor.name.contains("no") { Decision::Deny } else { Decision::Admit };
                    let guests = guests.clone();
                    tokio::spawn(async move {
                        sleep(Duration::from_secs(2)).await;
                        guests.decide(chat, guest, decision);
                    });
                }
                GuestStage::Admitted => {
                    let now = Room { title: title.into(), epoch: 1, key: key.to_vec().into(), people: people.clone() };
                    if told.get(&guest) != Some(&now) {
                        guests.tell(chat, guest, now.seal(&visitor, &room, guest).unwrap());
                        told.insert(guest, now);
                    }
                }
            }
        }
    }
}
