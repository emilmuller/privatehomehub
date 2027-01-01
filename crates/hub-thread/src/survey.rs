//! Looks at the whole network, for as long as somebody wants to see it.
//!
//! Each router says which other routers it hears and who depends on it. That is asked anew in every round. A device that
//! depends on a router only has a number there, so it is asked once who it is, unless its router knows that. There is one
//! question at a time, because the answers go through the same air as what people want from their lamps.

use std::{
    collections::{BTreeMap, BTreeSet},
    convert::Infallible,
    future::pending,
    net::Ipv6Addr,
    time::{Duration, Instant},
};

use openthread::{OpenThread, OtError};
use tokio::{
    sync::{mpsc::UnboundedReceiver, watch},
    time::{sleep, timeout},
};

use crate::{
    Link, Member, MemberKind, Mesh, Role, State,
    network::Says,
    node::look,
    raw::{self, Answer, Hears, Profile, WHAT, WHO, WHOM_IT_HEARS},
};

/// From the end of one round to the next.
const PAUSE: Duration = Duration::from_secs(10);
/// How long a router may take for its answer, which can come from far away.
const PATIENCE: Duration = Duration::from_secs(5);
/// The same for a device that sleeps, and gets the question when it wakes up.
const PATIENCE_WITH_SLEEPERS: Duration = Duration::from_secs(10);
/// How often the routers are asked how strong everything is that they hear. It takes more messages, and changes slowly.
const STRENGTH_EVERY: u32 = 4;
/// Somebody who doesn't answer isn't asked again before that.
const AGAIN: Duration = Duration::from_secs(300);
/// After a long time, somebody else could have the short address of one that is known.
const STILL: Duration = Duration::from_secs(3600);
/// Thread 1.4, whose routers know much more about what they hear.
const KNOWS_STRENGTH: u16 = 5;
/// The part of a short address that says which one of its router somebody is. A router has 0 there.
const NUMBER: u16 = 0x1FF;
/// Where the number of the router begins.
const ROUTER: u32 = 10;

/// Never returns.
pub async fn survey(ot: &OpenThread<'_>, says: &Says) -> Infallible {
    let mut asks = Asks { ot, answers: raw::answers(), wanted: says.wanted.clone(), late: Vec::new() };
    let mut known = Known::default();
    loop {
        asks.until_wanted().await;
        if round(&mut asks, &mut known, &says.mesh).await {
            known.rounds += 1;
            show(ot, &known, &says.mesh);
            sleep(PAUSE).await;
        } else {
            // It looks for the network, or nobody wants to know it any more.
            sleep(Duration::from_secs(1)).await;
        }
    }
}

fn show(ot: &OpenThread, known: &Known, says: &watch::Sender<Mesh>) {
    let mesh = known.mesh(&look(ot), &raw::ways_out(ot));
    says.send_if_modified(|before| {
        let is_new = *before != mesh;
        *before = mesh;
        is_new
    });
}

/// Asks everyone once. Says whether it got to the end.
async fn round(asks: &mut Asks<'_, '_>, known: &mut Known, says: &watch::Sender<Mesh>) -> bool {
    let here = look(asks.ot);
    if matches!(here.role, Role::Off | Role::Searching) {
        *known = Known::default();
        says.send_replace(Mesh::default());
        return false;
    }
    known.begins(&here);
    show(asks.ot, known, says);
    for router in known.routers.clone() {
        if !asks.is_wanted() {
            return false;
        }
        let is_first = !known.profiles.contains_key(&router);
        let about: Vec<u8> =
            WHO.iter().chain(&WHOM_IT_HEARS).chain(is_first.then_some(&WHAT).into_iter().flatten()).copied().collect();
        if let Some(profile) = asks.who(router, &about, PATIENCE).await {
            known.router_says(router, profile);
            show(asks.ot, known, says);
        }
    }
    for (router, has_children) in known.know_strength() {
        for ask in [raw::ask_about_routers, raw::ask_about_children].into_iter().take(1 + usize::from(has_children)) {
            if !asks.is_wanted() {
                return false;
            }
            for one in asks.whom(router, ask).await {
                known.hears(router, one);
            }
        }
        show(asks.ot, known, says);
    }
    for (child, is_awake) in known.unknown(Instant::now()) {
        if !asks.is_wanted() {
            return false;
        }
        known.asked.insert(child, Instant::now());
        let about: Vec<u8> = WHO.iter().chain(&WHAT).copied().collect();
        let patience = if is_awake { PATIENCE } else { PATIENCE_WITH_SLEEPERS };
        let said = asks.who(child, &about, patience).await;
        for profile in asks.late.drain(..).chain(said) {
            known.child_says(profile);
        }
        show(asks.ot, known, says);
    }
    true
}

struct Asks<'a, 'b> {
    ot: &'a OpenThread<'b>,
    answers: UnboundedReceiver<Answer>,
    wanted: watch::Receiver<Option<Instant>>,
    /// What somebody has said after nobody waited for it any more, because they slept for long.
    late: Vec<Profile>,
}

impl Asks<'_, '_> {
    fn is_wanted(&self) -> bool {
        self.wanted.borrow().is_some_and(|until| until > Instant::now())
    }

    async fn until_wanted(&mut self) {
        while !self.is_wanted() {
            if self.wanted.changed().await.is_err() {
                pending::<()>().await;
            }
        }
    }

    /// What somebody says about itself.
    async fn who(&mut self, member: u16, about: &[u8], patience: Duration) -> Option<Profile> {
        let to = place_of(member, &raw::addresses(self.ot).iter().find(|address| address.is_place)?.ip);
        self.forget();
        raw::ask(self.ot, &to, about).inspect_err(|error| tracing::debug!("No question was sent: {error}")).ok()?;
        let answer = async {
            loop {
                match self.answers.recv().await? {
                    Answer::Profile(profile) if profile.short_address == Some(member) => return Some(profile),
                    Answer::Profile(profile) => self.late.push(profile),
                    _ => {}
                }
            }
        };
        let answer = timeout(patience, answer).await.ok().flatten();
        if answer.is_none() {
            tracing::debug!("{member:04x} doesn't say who it is");
        }
        answer
    }

    /// Whom a router hears, and how well.
    async fn whom(&mut self, router: u16, ask: fn(&OpenThread, u16) -> Result<(), OtError>) -> Vec<Hears> {
        self.forget();
        if let Err(error) = ask(self.ot, router) {
            tracing::debug!("No question was sent: {error}");
            return Vec::new();
        }
        let mut all = Vec::new();
        let answers = async {
            while let Some(Answer::Hears(one)) = self.answers.recv().await {
                all.push(one);
            }
        };
        if timeout(PATIENCE, answers).await.is_err() {
            raw::stop_asking(self.ot);
        }
        all
    }

    fn forget(&mut self) {
        while let Ok(answer) = self.answers.try_recv() {
            if let Answer::Profile(profile) = answer {
                self.late.push(profile);
            }
        }
    }
}

/// The address of a member by its short one, seen from the same kind of address of this node.
fn place_of(member: u16, own: &Ipv6Addr) -> Ipv6Addr {
    let mut parts = own.segments();
    parts[7] = member;
    parts.into()
}

/// What the members have said.
#[derive(Default)]
struct Known {
    partition: u32,
    rounds: u32,
    /// The other routers that there are.
    routers: Vec<u16>,
    /// What each of them said last.
    profiles: BTreeMap<u16, Profile>,
    /// Who the others are.
    children: BTreeMap<u16, Profile>,
    /// How strong the first hears the second.
    strength: BTreeMap<(u16, u16), Hears>,
    /// When somebody was asked who it is.
    asked: BTreeMap<u16, Instant>,
}

impl Known {
    fn begins(&mut self, here: &State) {
        if self.partition != here.partition {
            *self = Self { partition: here.partition, rounds: self.rounds, ..Self::default() };
        }
        self.routers =
            here.routers.iter().map(|one| one.short_address).filter(|one| *one != here.short_address).collect();
        let routers = &self.routers;
        self.profiles.retain(|router, _| routers.contains(router));
        // Its own it knows by itself.
        let own: Vec<_> = here.neighbors.iter().filter(|one| one.is_child).collect();
        self.children.retain(|child, _| {
            router_of(*child) != here.short_address || own.iter().any(|one| one.short_address == *child)
        });
        for child in own {
            let who = self.children.entry(child.short_address).or_default();
            who.radio_address = Some(child.radio_address);
        }
    }

    fn router_says(&mut self, router: u16, mut profile: Profile) {
        // These are only asked once, because they stay the same.
        if let Some(before) = self.profiles.remove(&router) {
            profile.version = profile.version.or(before.version);
            profile.maker = profile.maker.or(before.maker);
            profile.product = profile.product.or(before.product);
        }
        // Whoever has gone somewhere else gets another short address, and somebody else can get this one later.
        let is_gone = |child: &u16| {
            router_of(*child) == router && profile.children.iter().all(|one| router | one.number != *child)
        };
        self.children.retain(|child, _| !is_gone(child));
        self.asked.retain(|child, _| !is_gone(child));
        self.strength.retain(|(_, child), _| *child & NUMBER == 0 || !is_gone(child));
        self.profiles.insert(router, profile);
    }

    /// The routers to ask how strong everything is that they hear, and whether anyone depends on them.
    fn know_strength(&self) -> Vec<(u16, bool)> {
        let is_time = self.rounds.is_multiple_of(STRENGTH_EVERY);
        let can = self.profiles.iter().filter(|(_, one)| is_time && one.version >= Some(KNOWS_STRENGTH));
        can.map(|(router, one)| (*router, !one.children.is_empty())).collect()
    }

    fn hears(&mut self, router: u16, one: Hears) {
        if one.short_address & NUMBER != 0 {
            self.children.entry(one.short_address).or_default().radio_address = Some(one.radio_address);
            self.asked.insert(one.short_address, Instant::now());
        }
        self.strength.insert((router, one.short_address), one);
    }

    /// Those that nobody knows yet, or not for sure any more, and whether they listen all the time. Those that answer
    /// quickly come first.
    fn unknown(&self, now: Instant) -> Vec<(u16, bool)> {
        let children = self
            .profiles
            .iter()
            .flat_map(|(router, one)| one.children.iter().map(move |child| (router | child.number, child.is_awake)));
        let is_known = |child: &u16| self.children.get(child).is_some_and(|one| one.radio_address.is_some());
        let is_due = |child: &u16| {
            let wait = if is_known(child) { STILL } else { AGAIN };
            self.asked.get(child).is_none_or(|at| now.duration_since(*at) >= wait)
        };
        let mut unknown: Vec<_> = children.filter(|(child, _)| is_due(child)).collect();
        unknown.sort_by_key(|(child, is_awake)| (is_known(child), !is_awake));
        unknown
    }

    fn child_says(&mut self, profile: Profile) {
        if let Some(child) = profile.short_address.filter(|address| address & NUMBER != 0) {
            self.children.insert(child, profile);
        }
    }

    /// Everything together, with what this node itself knows right now.
    fn mesh(&self, here: &State, out: &BTreeSet<u16>) -> Mesh {
        if here.routers.is_empty() && here.neighbors.is_empty() {
            return Mesh::default();
        }
        let own = here.short_address;
        let member = |short_address: u16, kind, who: Option<&Profile>, links| Member {
            short_address,
            radio_address: who.and_then(|who| who.radio_address),
            kind,
            leads_out: out.contains(&short_address),
            maker: who.and_then(|who| who.maker.clone()),
            product: who.and_then(|who| who.product.clone()),
            links,
        };
        let link = |hears: u16, to: u16, quality: u8| {
            let strength = self.strength.get(&(hears, to));
            Link {
                to,
                quality: (1..=3).contains(&quality).then_some(quality),
                signal: strength.and_then(|one| one.signal),
                lost_frames: strength.and_then(|one| one.lost_frames),
                lost_messages: strength.and_then(|one| one.lost_messages),
            }
        };
        // What this node hears itself is newer than all that others say.
        let heard_here = |other: u16, quality: u8| {
            let neighbor = here.neighbors.iter().find(|one| one.short_address == other);
            Link {
                to: other,
                quality: (1..=3).contains(&quality).then_some(quality),
                signal: neighbor.and_then(|one| one.signal),
                lost_frames: neighbor.map(|one| one.lost_frames),
                lost_messages: neighbor.map(|one| one.lost_messages),
            }
        };
        let mut members = Vec::new();
        for router in &here.routers {
            let address = router.short_address;
            if address == own {
                let heard = here.routers.iter().filter(|one| one.is_direct && one.short_address != own);
                let links = heard.map(|one| heard_here(one.short_address, one.quality_in.min(one.quality_out)));
                members.push(Member {
                    radio_address: Some(here.radio_address),
                    ..member(own, MemberKind::Router, None, links.collect())
                });
                for child in here.neighbors.iter().filter(|one| one.is_child) {
                    let kind = if child.is_awake { MemberKind::Awake } else { MemberKind::Sleeping };
                    let up = Link { to: own, ..heard_here(child.short_address, child.quality) };
                    let who = self.children.get(&child.short_address);
                    members.push(member(child.short_address, kind, who, vec![up]));
                }
                continue;
            }
            let profile = self.profiles.get(&address);
            let routes = profile.map(|one| one.routes.as_slice()).unwrap_or_default().iter();
            let heard = routes.map(|(number, quality)| (u16::from(*number) << ROUTER, quality[0].min(quality[1])));
            let heard = heard
                .filter(|(other, _)| *other != address && here.routers.iter().any(|one| one.short_address == *other));
            let links = heard.map(|(other, quality)| link(address, other, quality)).collect();
            let known = member(address, MemberKind::Router, profile, links);
            // The list of all routers has the address of each that this node hears.
            let radio_address = known.radio_address.or(Some(router.radio_address).filter(|address| *address != 0));
            members.push(Member { radio_address, ..known });
            for child in profile.map(|one| one.children.as_slice()).unwrap_or_default() {
                let (short, kind) =
                    (address | child.number, if child.is_awake { MemberKind::Awake } else { MemberKind::Sleeping });
                let up = Link { to: address, ..link(address, short, child.quality) };
                let one = member(short, kind, self.children.get(&short), vec![up]);
                // This node may have no place of its own among the routers.
                let radio_address = if short == own { Some(here.radio_address) } else { one.radio_address };
                members.push(Member { radio_address, ..one });
            }
        }
        Mesh { members, rounds: self.rounds }
    }
}

/// The short address of the router that somebody depends on.
fn router_of(member: u16) -> u16 {
    member >> ROUTER << ROUTER
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Neighbor, Router, raw::Child};

    const HUB: u16 = 0x0400;
    const PLUG: u16 = 0x0800;
    const LAMP: u16 = 0x0C00;

    fn router(short_address: u16, radio_address: u64) -> Router {
        Router {
            radio_address,
            short_address,
            number: (short_address >> ROUTER) as u8,
            through: 1,
            cost: 1,
            quality_in: 3,
            quality_out: 2,
            is_direct: short_address == PLUG,
        }
    }

    /// This node, a plug that it hears, and a lamp that only the plug hears.
    fn here() -> State {
        let neighbor = Neighbor {
            radio_address: 20,
            short_address: PLUG,
            age: 1,
            signal: Some(-61),
            last_signal: Some(-60),
            quality: 3,
            lost_frames: 9,
            lost_messages: 1,
            is_awake: true,
            is_child: false,
        };
        State {
            role: Role::Router,
            partition: 7,
            short_address: HUB,
            radio_address: 10,
            neighbors: vec![neighbor],
            routers: vec![router(HUB, 10), router(PLUG, 20), router(LAMP, 0)],
            ..State::default()
        }
    }

    fn plug(children: &[u16]) -> Profile {
        Profile {
            short_address: Some(PLUG),
            radio_address: Some(20),
            version: Some(KNOWS_STRENGTH),
            maker: Some("Maker".into()),
            routes: vec![((HUB >> ROUTER) as u8, [3, 3]), ((LAMP >> ROUTER) as u8, [2, 1])],
            children: children.iter().map(|number| Child { number: *number, quality: 2, is_awake: false }).collect(),
            ..Profile::default()
        }
    }

    fn member(mesh: &Mesh, address: u16) -> Option<Member> {
        mesh.members.iter().find(|one| one.short_address == address).cloned()
    }

    #[test]
    fn what_all_say_becomes_one_picture() {
        let (here, mut known) = (here(), Known::default());
        known.begins(&here);
        assert_eq!(known.routers, [PLUG, LAMP], "nobody asks itself");
        known.router_says(PLUG, plug(&[3]));
        let mesh = known.mesh(&here, &BTreeSet::from([LAMP]));
        let hub = member(&mesh, HUB).unwrap();
        assert_eq!((hub.radio_address, hub.links.len()), (Some(10), 1), "it doesn't hear the lamp");
        assert_eq!((hub.links[0].quality, hub.links[0].signal), (Some(2), Some(-61)), "the worse direction counts");
        let plug = member(&mesh, PLUG).unwrap();
        assert_eq!(
            plug.links.iter().map(|link| (link.to, link.quality)).collect::<Vec<_>>(),
            [(HUB, Some(3)), (LAMP, Some(1))]
        );
        let lamp = member(&mesh, LAMP).unwrap();
        assert_eq!((lamp.radio_address, lamp.leads_out), (None, true), "it hasn't answered yet");
        let sensor = member(&mesh, PLUG | 3).unwrap();
        assert_eq!((sensor.kind, sensor.radio_address, sensor.links[0].to), (MemberKind::Sleeping, None, PLUG));

        known.child_says(Profile { short_address: Some(PLUG | 3), radio_address: Some(33), ..Profile::default() });
        known.hears(
            PLUG,
            Hears {
                short_address: PLUG | 3,
                radio_address: 33,
                signal: Some(-88),
                lost_frames: Some(20),
                lost_messages: Some(4),
            },
        );
        let sensor = member(&known.mesh(&here, &BTreeSet::new()), PLUG | 3).unwrap();
        assert_eq!((sensor.radio_address, sensor.links[0].signal), (Some(33), Some(-88)));
    }

    #[test]
    fn nobody_is_asked_twice_for_nothing() {
        let (here, mut known, now) = (here(), Known::default(), Instant::now());
        known.begins(&here);
        known.router_says(PLUG, plug(&[3, 4]));
        assert_eq!(known.unknown(now).len(), 2);
        known.asked.extend([(PLUG | 3, now), (PLUG | 4, now)]);
        known.child_says(Profile { short_address: Some(PLUG | 3), radio_address: Some(33), ..Profile::default() });
        assert!(known.unknown(now).is_empty());
        let later: Vec<u16> = known.unknown(now + AGAIN).into_iter().map(|(child, _)| child).collect();
        assert_eq!(later, [PLUG | 4], "only the one that hasn't answered");

        // What was only asked once is still known, and the address of a sensor that is gone can belong to somebody else.
        known.router_says(PLUG, Profile { maker: None, ..plug(&[4]) });
        assert_eq!(known.profiles[&PLUG].maker.as_deref(), Some("Maker"));
        known.router_says(PLUG, plug(&[3, 4]));
        assert_eq!(known.unknown(now).into_iter().map(|(child, _)| child).collect::<Vec<_>>(), [PLUG | 3]);
        assert_eq!(known.children.get(&(PLUG | 3)).and_then(|one| one.radio_address), None);

        known.begins(&State { partition: 8, ..here });
        assert!(known.profiles.is_empty(), "after the network has fallen apart, everything can be different");
    }
}
