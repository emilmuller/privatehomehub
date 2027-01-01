//! Runs complete hubs and talks to them the way an app does.
//!
//! PostgreSQL is downloaded once and kept in `target`. It refuses to run as root, so these tests do too.

mod common;

use std::collections::BTreeSet;

use common::{TestHub, connect, family, form, hears, owner, password_link, refusal, role, sees};
use futures::StreamExt;
use hub_client::{
    Error, Hub as FoundHub, ItIsMe, SavedSession, Session,
    protocol::{
        Audience, ChangePlace, Changed, HubLink, LinkPurpose, Location, NewPlace, ProblemCode, RestorePointReason,
        Role, SavePlace,
    },
};
use hub_crypto::secret::new_secret;
use hub_home::rooms::Kept;
use hub_server::{Config, Maintenance, WayBack};
use sqlx::{Connection, PgConnection};
use uuid::Uuid;

/// As with a memory card: the app has put a secret there before the hub started for the first time.
#[tokio::test]
async fn an_app_recognizes_the_hub_that_it_has_prepared() {
    let (secret, other) = (new_secret(), new_secret());
    let hub = TestHub::start_with(|config| {
        std::fs::write(config.data.as_ref().unwrap().join("setup-secret.txt"), &secret).unwrap();
    })
    .await;
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    assert!(found.prepared_link(&other).is_none());
    let link = found.prepared_link(&secret).unwrap();
    assert_eq!(found.inspect(&link).await.unwrap().purpose, LinkPurpose::Claim);
    assert_eq!(hub.setup_link().secret, link.secret);

    // Once somebody owns it, it says nothing about the secret any more.
    owner(&hub).await;
    assert!(!hub.folder.path().join("setup-secret.txt").exists());
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    assert!(found.info().proof.is_none() && found.prepared_link(&secret).is_none());
    assert_eq!(refusal(found.inspect(&link).await.unwrap_err()), ProblemCode::LinkNotValid);
}

#[tokio::test]
async fn setting_up_signing_in_and_inviting() {
    let hub = TestHub::start().await;
    let link = hub.setup_link();
    let found = FoundHub::from_link(&link).await.unwrap();
    assert!(!found.info().claimed);
    assert_eq!(found.inspect(&link).await.unwrap().purpose, LinkPurpose::Claim);
    assert!(hub.folder.path().join("setup-link.txt").exists());

    let first = owner(&hub).await;
    let me = first.me().await.unwrap();
    assert_eq!((me.username.as_str(), me.person.name.as_str(), me.role), ("emil", "Emil Müller", Role::Owner));
    assert_eq!((me.hub.name.as_str(), me.hub.claimed), ("The Müllers", true));

    // The link worked once and is gone.
    assert!(!hub.folder.path().join("setup-link.txt").exists());
    assert_eq!(refusal(found.inspect(&link).await.unwrap_err()), ProblemCode::LinkNotValid);

    // A second device, that only knows the address.
    let address = hub.running.address.to_string();
    let found = FoundHub::find(&address).await.unwrap();
    assert_eq!(found.key(), hub.running.key);
    assert!(matches!(found.sign_in("emil", "wrong horse").await, Err(Error::WrongPassword)));
    assert!(matches!(found.sign_in("nobody", "correct horse").await, Err(Error::WrongPassword)));
    let second = found.sign_in("EMIL", "correct horse").await.unwrap();
    assert!(second.account_key() == first.account_key());
    let devices = second.devices().await.unwrap();
    assert_eq!((devices.len(), devices.iter().filter(|d| d.current).count()), (2, 1));

    // Without its session the second device needs the password, and is still the same device after that.
    let locked = second.save().locked();
    assert!(!locked.is_open() && Session::restore(locked.clone()).await.is_err());
    assert!(matches!(found.sign_in_again(&locked, "wrong horse").await, Err(Error::WrongPassword)));
    let device = second.me().await.unwrap().device_id;
    first.rename_device(device, " Kitchen  laptop ").await.unwrap();
    let again = found.sign_in_again(&locked, "correct horse").await.unwrap();
    assert_eq!(again.me().await.unwrap().device_id, device);
    let named = again.devices().await.unwrap().into_iter().find(|one| one.id == device).unwrap();
    assert_eq!(named.name, "Kitchen laptop");
    assert!(second.me().await.unwrap_err().is_signed_out());
    assert_eq!(again.devices().await.unwrap().len(), 2);
    let second = again;

    // Anna is a person first and gets an account later.
    let anna = first.add_person("Anna").await.unwrap();
    let link: HubLink = first.invite(anna.id, false).await.unwrap().link.parse().unwrap();
    let details = found.inspect(&link).await.unwrap();
    assert_eq!((details.purpose, details.person_name.as_deref()), (LinkPurpose::Join, Some("Anna")));
    let taken = found.sign_up(&link, form("emil", "Anna", "battery staple")).await.err().unwrap();
    assert_eq!(refusal(taken), ProblemCode::UsernameTaken);
    let anna_session = found.sign_up(&link, form("anna", "Anna", "battery staple")).await.unwrap();
    let me = anna_session.me().await.unwrap();
    assert_eq!((me.person.id, me.role), (anna.id, Role::Member));
    let people = anna_session.people().await.unwrap();
    assert_eq!(people.iter().map(|p| p.person.name.as_str()).collect::<Vec<_>>(), ["Anna", "Emil Müller"]);
    assert!(people.iter().all(|p| p.account.is_some()));

    // Members cannot act for the owner or touch other people's devices.
    assert_eq!(refusal(anna_session.restore_points().await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna_session.invite(anna.id, false).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna_session.sign_out_device(devices[0].id).await.unwrap_err()), ProblemCode::NotFound);

    // Everybody at home knows where it is, and the owner says so.
    assert_eq!(anna_session.location().await.unwrap(), None);
    let mut location = Location {
        address: "Storgata 12,  0155 Oslo".into(),
        latitude: 59.91,
        longitude: 10.75,
        country: Some("no".into()),
    };
    assert_eq!(refusal(anna_session.set_location(&location).await.unwrap_err()), ProblemCode::NotAllowed);
    first.set_location(&location).await.unwrap();
    location.latitude = 69.65;
    first.set_location(&location).await.unwrap();
    let known = anna_session.location().await.unwrap().unwrap();
    assert_eq!((known.address.as_str(), known.latitude), ("Storgata 12, 0155 Oslo", 69.65));
    assert_eq!(known.country.as_deref(), Some("NO"));

    // Saved places are for the family, or for nobody else.
    let place = |name: &str| NewPlace {
        name: name.into(),
        address: String::new(),
        latitude: 59.9,
        longitude: 10.7,
        icon: None,
        country: None,
    };
    let names = async |session: &Session| {
        let places = session.saved_places().await.unwrap();
        places.into_iter().map(|saved| saved.place.name).collect::<Vec<_>>()
    };
    let change = |name: &str, icon: Option<&str>| ChangePlace { name: name.into(), icon: icon.map(Into::into) };
    let shared = SavePlace { audience: Audience::Home, place: place("Kindergarten") };
    let secret = SavePlace { audience: Audience::Private, place: place("Jeweller") };
    let (shared, secret) = (first.save_place(&shared).await.unwrap(), first.save_place(&secret).await.unwrap());
    assert_eq!(names(&first).await, ["Jeweller", "Kindergarten"]);
    assert_eq!(names(&anna_session).await, ["Kindergarten"]);
    assert_eq!(
        refusal(anna_session.change_place(secret.id, &change("Shop", None)).await.unwrap_err()),
        ProblemCode::NotFound
    );
    assert_eq!(refusal(anna_session.remove_place(secret.id).await.unwrap_err()), ProblemCode::NotFound);
    anna_session.change_place(shared.id, &change("School", Some("🏫"))).await.unwrap();
    assert_eq!(
        refusal(first.change_place(shared.id, &change("School", Some("school"))).await.unwrap_err()),
        ProblemCode::BadRequest
    );
    first.remove_place(secret.id).await.unwrap();
    assert_eq!(names(&first).await, ["School"]);
    assert_eq!(first.saved_places().await.unwrap()[0].place.icon.as_deref(), Some("🏫"));

    first.rename_hub("The cabin").await.unwrap();
    assert_eq!(anna_session.me().await.unwrap().hub.name, "The cabin");

    // Signing out one device leaves the other one alone.
    second.sign_out().await.unwrap();
    assert!(second.me().await.unwrap_err().is_signed_out());
    first.me().await.unwrap();
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn the_owner_can_have_help() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let [emils, annas] = [&emil, &anna].map(async |who| who.me().await.unwrap().person.id);
    let (emils, annas) = (emils.await, annas.await);

    // Nobody gives themselves more than they have.
    assert_eq!(refusal(anna.change_role(annas, Role::Administrator).await.unwrap_err()), ProblemCode::NotAllowed);
    let mut changes = anna.changes();
    assert_eq!(changes.next().await, Some(Changed::EVERYTHING));
    emil.change_role(annas, Role::Administrator).await.unwrap();
    assert!(hears(&mut changes, "accounts").await);
    assert_eq!(anna.me().await.unwrap().role, Role::Administrator);
    let people = emil.people().await.unwrap();
    let known = people.iter().find(|person| person.person.id == annas).unwrap();
    assert_eq!(known.account.as_ref().unwrap().role, Role::Administrator);

    // She takes care of the hub, and of those who have no account.
    anna.rename_hub("The cabin").await.unwrap();
    anna.restore_points().await.unwrap();
    let leo = emil.add_person("Leo").await.unwrap();
    anna.rename_person(leo.id, "Leo Müller").await.unwrap();
    anna.invite(leo.id, false).await.unwrap();

    // What opens everybody's private things stays with the owner, and so does who has a say. Nobody can take that away.
    assert_eq!(refusal(anna.recovery_key().await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna.change_role(emils, Role::Member).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(emil.change_role(emils, Role::Member).await.unwrap_err()), ProblemCode::Refused);
    assert_eq!(refusal(emil.change_role(annas, Role::Owner).await.unwrap_err()), ProblemCode::Refused);

    // It ends at once, also on devices that are signed in.
    emil.change_role(annas, Role::Member).await.unwrap();
    assert_eq!(refusal(anna.rename_hub("Mine").await.unwrap_err()), ProblemCode::NotAllowed);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn an_account_can_be_removed_and_restored() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let [emils, annas] = [&emil, &anna].map(async |who| who.me().await.unwrap().person.id);
    let (emils, annas) = (emils.await, annas.await);
    let saved = anna.save();

    // Nobody can remove the owner, and members nobody at all.
    assert_eq!(refusal(anna.remove_account(emils).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(emil.remove_account(emils).await.unwrap_err()), ProblemCode::Refused);

    // She is signed out at once, everywhere, and cannot come back in.
    let mut changes = anna.changes();
    assert_eq!(changes.next().await, Some(Changed::EVERYTHING));
    emil.remove_account(annas).await.unwrap();
    while changes.next().await.is_some() {}
    assert!(anna.me().await.unwrap_err().is_signed_out());
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    let refused = found.sign_in("anna", "battery staple").await.err().unwrap();
    assert_eq!(refusal(refused), ProblemCode::Refused);
    assert!(matches!(found.sign_in("anna", "something else").await, Err(Error::WrongPassword)));

    // The others see it, and nobody takes her out of the home for good by accident.
    let people = emil.people().await.unwrap();
    let known = people.iter().find(|person| person.person.id == annas).unwrap();
    assert!(known.account.is_none());
    assert_eq!(known.removed.as_ref().unwrap().username, "anna");
    assert_eq!(refusal(emil.remove_person(annas).await.unwrap_err()), ProblemCode::Refused);

    // It stays that way after a restart, and everything is as before once it is restored.
    let hub = hub.restart().await;
    let emil = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    let emil = emil.sign_in("emil", "correct horse").await.unwrap();
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    assert!(found.sign_in("anna", "battery staple").await.is_err());
    emil.restore_account(annas).await.unwrap();
    assert!(Session::restore(saved).await.unwrap().me().await.unwrap_err().is_signed_out());
    let anna = found.sign_in("anna", "battery staple").await.unwrap();
    assert_eq!(anna.me().await.unwrap().person.id, annas);

    // Only the owner removes an administrator.
    let leo = emil.add_person("Leo").await.unwrap();
    let link: HubLink = emil.invite(leo.id, false).await.unwrap().link.parse().unwrap();
    let leos = FoundHub::from_link(&link).await.unwrap();
    let leos = leos.sign_up(&link, form("leo", "Leo", "a long password")).await.unwrap();
    for person in [annas, leo.id] {
        emil.change_role(person, Role::Administrator).await.unwrap();
    }
    assert_eq!(refusal(anna.remove_account(leo.id).await.unwrap_err()), ProblemCode::NotAllowed);
    emil.change_role(leo.id, Role::Member).await.unwrap();
    anna.remove_account(leo.id).await.unwrap();
    assert!(leos.me().await.unwrap_err().is_signed_out());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn staying_signed_in_and_recovering() {
    let hub = TestHub::start().await;
    let saved = owner(&hub).await.save();
    let stored = serde_json::to_string(&saved).unwrap();
    assert!(stored.len() < 2_560, "Windows cannot store {} bytes", stored.len());

    // Still signed in after both the app and the hub were restarted.
    let hub = hub.restart().await;
    assert!(hub.running.setup_link.is_none());
    let session = Session::restore(serde_json::from_str(&stored).unwrap()).await.unwrap();
    session.me().await.unwrap();

    // A stolen session token is worthless without the key of the device.
    let other = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    let other = other.sign_in("emil", "correct horse").await.unwrap().save();
    let mut stolen = serde_json::to_value(&saved).unwrap();
    stolen["device_key"] = serde_json::to_value(&other).unwrap()["device_key"].clone();
    let thief = Session::restore(serde_json::from_value::<SavedSession>(stolen).unwrap()).await.unwrap();
    assert!(thief.me().await.unwrap_err().is_signed_out());

    // Another computer that answers at the hub's address is noticed.
    let mut moved = serde_json::to_value(&saved).unwrap();
    let impostor = TestHub::start().await;
    moved["addresses"][0] = impostor.running.address.to_string().into();
    let result = Session::restore(serde_json::from_value(moved).unwrap()).await;
    assert!(matches!(result.err(), Some(Error::NotTheHub)));
    impostor.running.stop().await.unwrap();

    // Whoever gets a link for another password starts over with it.
    let link = password_link(&hub, "emil").await;
    session.choose_code("4711").await.unwrap();
    let found = FoundHub::from_link(&link).await.unwrap();
    assert_eq!(found.inspect(&link).await.unwrap().username.as_deref(), Some("emil"));
    let recovered = found.sign_up(&link, form("", "", "a new password")).await.unwrap();
    assert_eq!(recovered.me().await.unwrap().person.name, "Emil Müller");
    assert!(session.me().await.unwrap_err().is_signed_out());
    assert!(matches!(found.sign_in("emil", "correct horse").await, Err(Error::WrongPassword)));
    assert!(matches!(found.sign_in_with_code(&session.save(), "4711").await, Err(Error::NoCode)));
    found.sign_in("emil", "a new password").await.unwrap();
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn changing_the_password() {
    let hub = TestHub::start().await;
    let session = owner(&hub).await;
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    let phone = found.sign_in("emil", "correct horse").await.unwrap();
    let old = || ItIsMe::Password("correct horse".into());
    session.choose_code("4711").await.unwrap();
    phone.choose_code("1234").await.unwrap();

    // Being signed in is not enough, and neither is the code of this device.
    for wrong in ["wrong horse", "4711"] {
        let refused = session.change_password(ItIsMe::Password(wrong.into()), "somebody else's idea", true).await;
        assert!(matches!(refused, Err(Error::WrongPassword)), "{refused:?}");
    }

    // A link to choose another one is of no use after that.
    let link = password_link(&hub, "emil").await;
    session.change_password(old(), "a new password", false).await.unwrap();
    assert!(found.inspect(&link).await.is_err());
    assert!(matches!(found.sign_in("emil", "correct horse").await, Err(Error::WrongPassword)));

    // Everything that is private still opens, and nobody was signed out.
    let other = found.sign_in("emil", "a new password").await.unwrap();
    assert_eq!(other.account_key().as_bytes(), session.account_key().as_bytes());
    phone.me().await.unwrap();
    assert_eq!(session.devices().await.unwrap().len(), 3);

    // This time somebody else knows the password.
    let new = ItIsMe::Password("a new password".into());
    session.change_password(new, "yet another password", true).await.unwrap();
    assert_eq!(session.devices().await.unwrap().len(), 1);
    for gone in [&phone, &other] {
        assert!(gone.me().await.unwrap_err().is_signed_out());
    }
    assert!(matches!(found.sign_in_with_code(&phone.save().locked(), "1234").await, Err(Error::NoCode)));
    session.lock().await.unwrap();
    found.sign_in_with_code(&session.save().locked(), "4711").await.unwrap();
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_code_gets_in_on_a_shared_device() {
    let hub = TestHub::start().await;
    let session = owner(&hub).await;
    let found = FoundHub::find(&hub.running.address.to_string()).await.unwrap();
    // Leaving only locks where something leads back.
    assert!(matches!(session.lock().await, Err(Error::Refused(problem)) if problem.code == ProblemCode::NotFound));

    session.choose_code("4711").await.unwrap();
    let stored = serde_json::to_string(&session.save()).unwrap();
    assert!(stored.len() < 2_560, "Windows cannot store {} bytes", stored.len());
    session.lock().await.unwrap();
    assert!(session.me().await.unwrap_err().is_signed_out());

    let locked = session.save().locked();
    assert!(locked.has_code() && !locked.is_open());
    let again = found.sign_in_with_code(&locked, "4711").await.unwrap();
    assert_eq!(again.me().await.unwrap().username, "emil");
    assert_eq!(again.account_key().as_bytes(), session.account_key().as_bytes());
    assert_eq!(again.devices().await.unwrap().len(), 1);

    // It is of no use on another device, not even next to the key of that one.
    let other = found.sign_in("emil", "correct horse").await.unwrap();
    let mut elsewhere = serde_json::to_value(other.save().locked()).unwrap();
    elsewhere["code"] = serde_json::to_value(&locked).unwrap()["code"].clone();
    let elsewhere = serde_json::from_value::<SavedSession>(elsewhere).unwrap();
    assert!(matches!(found.sign_in_with_code(&elsewhere, "4711").await, Err(Error::NoCode)));

    // Five wrong ones, and not even the right one gets in any more, until the password does.
    let locked = again.save().locked();
    for left in (0..5).rev() {
        let wrong = found.sign_in_with_code(&locked, "0000").await;
        assert!(matches!(wrong, Err(Error::WrongCode { left: now }) if now == left), "{left}: {:?}", wrong.err());
    }
    assert!(matches!(found.sign_in_with_code(&locked, "4711").await, Err(Error::NoCode)));
    let back = found.sign_in_again(&locked, "correct horse").await.unwrap().save().locked();
    let back = found.sign_in_with_code(&back, "4711").await.unwrap();

    // Another code takes its place, and what the one before had sealed is worth nothing.
    back.choose_code("1234").await.unwrap();
    assert!(matches!(found.sign_in_with_code(&locked, "1234").await, Err(Error::NoCode)));
    let back = found.sign_in_with_code(&back.save().locked(), "1234").await.unwrap();

    // Signed out from somewhere else, as somebody does with a computer that is gone.
    let (gone, here) = (back.save().locked(), back.me().await.unwrap().device_id);
    other.sign_out_device(here).await.unwrap();
    assert!(matches!(found.sign_in_with_code(&gone, "1234").await, Err(Error::NoCode)));
    assert!(!found.sign_in_again(&gone, "correct horse").await.unwrap().has_code());

    // Nobody has to keep it.
    other.choose_code("9876").await.unwrap();
    other.forget_code().await.unwrap();
    assert!(!other.has_code() && !other.save().has_code());
    hub.running.stop().await.unwrap();
}

/// Somebody at the hub's computer does not disturb those who work with their assistant at that moment.
#[tokio::test(flavor = "multi_thread")]
async fn commands_next_to_a_running_hub_take_no_rooms_away() {
    let hub = TestHub::start().await;
    let session = owner(&hub).await;
    hub.assists(None, "create table lists (title text); insert into lists values ('Shoes')").await;
    let admin = role(hub.folder.path(), "admin", "hub_admin").database("postgres");
    let mut admin = connect(&admin).await;
    let mut rooms = async || -> Vec<String> {
        let rooms = "select format('%s %s', datname, oid) from pg_database where datname like 'room%' order by datname";
        sqlx::query_scalar(rooms).fetch_all(&mut admin).await.unwrap()
    };
    let before = rooms().await;
    assert!(before.len() > 1, "{before:?}");

    let config = Config { listen: hub.running.address, ..hub.config.clone() };
    for name in ["One", "Two", "Three"] {
        let maintenance = Maintenance::open(&config).await.unwrap();
        let point = maintenance.create_restore_point(name).await.unwrap();
        assert!(matches!(maintenance.recover("emil").await.unwrap(), WayBack::Code { .. }));
        session.add_person(name).await.unwrap();
        maintenance.restore(point.id).await.unwrap();
        assert!(session.people().await.unwrap().iter().all(|one| one.person.name != name));
        maintenance.close().await.unwrap();
    }
    // The hub can have made more of them in the meantime.
    let after = rooms().await;
    assert!(before.iter().all(|room| after.contains(room)), "{before:?} {after:?}");
    assert_eq!(hub.finds::<String>(None, "select title from lists").await, "Shoes");
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn restore_points_bring_back_people_but_never_touch_accounts() {
    let hub = TestHub::start().await;
    let session = owner(&hub).await;
    let point = session.create_restore_point("Before the experiment").await.unwrap();
    session.add_person("Imaginary friend").await.unwrap();
    assert_eq!(session.people().await.unwrap().len(), 2);

    let replaced = session.go_back_to(point.id).await.unwrap();
    assert_eq!(replaced.reason, RestorePointReason::BeforeRestore);
    assert_eq!(session.people().await.unwrap().len(), 1);
    session.me().await.unwrap();
    session.go_back_to(replaced.id).await.unwrap();
    assert_eq!(session.people().await.unwrap().len(), 2);
    assert!(session.restore_points().await.unwrap().iter().any(|p| p.label == "Before the experiment"));

    // The assistant changes how the home is made, and going back undoes that as well.
    let point = session.create_restore_point("Before the lists").await.unwrap();
    hub.assists(None, "create table lists (title text); insert into lists values ('Shoes')").await;
    assert_eq!(hub.finds::<i64>(None, "select count(*) from lists").await, 1);
    let made = session.go_back_to(point.id).await.unwrap();
    assert!(hub.finds::<bool>(None, "select to_regclass('lists') is null").await);
    session.go_back_to(made.id).await.unwrap();
    assert_eq!(hub.finds::<String>(None, "select title from lists").await, "Shoes");

    // What the hub needs stays, whatever the assistant tries.
    assert!(!matches!(hub.tries(None, "drop table people cascade").await, Ok(Kept::Yes)));
    assert_eq!(session.people().await.unwrap().len(), 2);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn everyone_with_an_account_is_at_home_whatever_the_home_goes_back_to() {
    let hub = TestHub::start().await;
    let emil = owner(&hub).await;
    let point = emil.create_restore_point("Before Anna came").await.unwrap();
    let anna = emil.add_person("Anna").await.unwrap();
    let link: HubLink = emil.invite(anna.id, false).await.unwrap().link.parse().unwrap();
    let found = FoundHub::from_link(&link).await.unwrap();
    found.sign_up(&link, form("anna", "Anna", "battery staple")).await.unwrap();
    emil.add_person("Ben").await.unwrap();
    let everyone = async || {
        let people = emil.people().await.unwrap().into_iter();
        people.map(|one| (one.person.name, one.account.is_some())).collect::<BTreeSet<_>>()
    };

    // Nobody knew Anna then, but the account stays. Ben had none.
    emil.go_back_to(point.id).await.unwrap();
    assert_eq!(everyone().await, [("Emil Müller".into(), true), ("anna".into(), true)].into());

    // The same if the hub starts with a home that knows nobody.
    let nobody = "delete from people; delete from entities where kind = 'person'";
    sqlx::raw_sql(nobody).execute(&mut hub.home().await).await.unwrap();
    assert_eq!(everyone().await, BTreeSet::new());
    let hub = hub.restart().await;
    assert_eq!(everyone().await, [("emil".into(), true), ("anna".into(), true)].into());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn what_is_private_is_out_of_reach_for_everyone_else() {
    let hub = TestHub::start().await;
    let (emil, anna) = (Uuid::now_v7(), Uuid::now_v7());
    let homes = hub.running.private_homes();
    let (emils, annas) = tokio::join!(homes.open(emil), homes.open(anna));
    let (emils, annas) = (emils.unwrap(), annas.unwrap());
    let secret = "create table diary (entry text); insert into diary values ('secret');
        insert into entities (kind, name) values ('note', 'secret')";
    hub.assists(Some(emil), secret).await;

    // Whoever has Anna's login or that of the family gets no further than what is theirs.
    for whose in [anna, Uuid::nil()] {
        let role = sees(hub.folder.path(), whose);
        let mut connection = connect(&role).await;
        let seen: i64 = sqlx::query_scalar(
            "select (select count(*) from entities where name = 'secret') + (select count(*) from hub.made_rows)
                + (select count(*) from hub.changes where became::text like '%secret%')",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!(seen, 0);
        let his = format!("sees_{}", &emil.simple().to_string()[18..]);
        for refused in [
            format!("set role {his}"),
            "set role hub_owner".into(),
            format!("insert into entities (kind, name, seen_by) values ('note', 'For Emil', '{emil}')"),
            format!(
                "update entities set seen_by = '{emil}'; select 1 / (select count(*) from entities where seen_by = '{emil}')"
            ),
            "create table mine (id int)".into(),
            "drop table entities cascade".into(),
            "alter table entities disable row level security".into(),
            "alter table entities no force row level security".into(),
            "drop policy seen on entities".into(),
        ] {
            let mut tx = connection.begin().await.unwrap();
            assert!(sqlx::raw_sql(sqlx::AssertSqlSafe(refused.clone())).execute(&mut *tx).await.is_err(), "{refused}");
        }
        for other in ["vault", "messages", "postgres", "template1"] {
            assert!(PgConnection::connect_with(&role.clone().database(other)).await.is_err(), "{other}");
        }

        // What Emil's assistant runs is not shown to anybody else.
        let room = emils.home.room().await.unwrap();
        let mut busy = room.connection().await.unwrap();
        sqlx::raw_sql("select 'something private'").execute(&mut *busy).await.unwrap();
        let seen: Vec<Option<String>> =
            sqlx::query_scalar("select query from pg_stat_activity").fetch_all(&mut connection).await.unwrap();
        assert!(!seen.iter().flatten().any(|query| query.contains("something private")), "{seen:?}");
    }

    // Everybody has restore points of their own, also just before the assistant changes something.
    let point = emils.restore_points.create_before_ai_change("Before a big change").await.unwrap().unwrap();
    assert_eq!(point.reason, RestorePointReason::BeforeAiChange);
    assert!(emils.restore_points.create_before_ai_change("Right after it").await.unwrap().is_none());
    assert!(annas.restore_points.list().await.unwrap().is_empty());
    hub.assists(Some(emil), "drop table diary").await;
    emils.restore_points.restore(point.id).await.unwrap();
    assert_eq!(hub.finds::<String>(Some(emil), "select entry from diary").await, "secret");
    assert!(hub.finds::<bool>(Some(anna), "select to_regclass('diary') is null").await);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn an_app_can_read_why_the_hub_is_not_there() {
    let folder = tempfile::tempdir().unwrap();
    let trouble = folder.path().join("trouble.txt");
    std::fs::create_dir(folder.path().join("secrets")).unwrap();
    std::fs::write(folder.path().join("secrets/identity"), "nonsense").unwrap();
    let config = common::config(folder.path(), "127.0.0.1:0");
    let error = hub_server::run(&config, |_| panic!("it cannot start")).await.unwrap_err();
    assert_eq!(std::fs::read_to_string(&trouble).unwrap(), format!("{error:#}"));
}

#[tokio::test]
async fn people_choose_their_own_picture() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let mut annas = anna.changes();
    assert_eq!(annas.next().await, Some(Changed::EVERYTHING));
    let (me, her) = (emil.me().await.unwrap().person.id, anna.me().await.unwrap().person.id);

    // Whatever is sent, the hub keeps a small square.
    let picture = |width, height| {
        let mut png = Vec::new();
        let picture = image::RgbImage::from_pixel(width, height, image::Rgb([200, 30, 90]));
        picture.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        png
    };
    emil.choose_picture(me, picture(1200, 900)).await.unwrap();
    assert!(hears(&mut annas, "pictures").await);
    let first = anna.pictures().await.unwrap();
    assert_eq!(first.iter().map(|picture| picture.person).collect::<Vec<_>>(), [me]);
    let shown = image::load_from_memory(&anna.picture(me).await.unwrap()).unwrap();
    assert_eq!((shown.width(), shown.height()), (512, 512));

    // Another picture has another version, and nonsense changes nothing.
    emil.choose_picture(me, picture(300, 400)).await.unwrap();
    let second = anna.pictures().await.unwrap();
    assert_ne!(first, second);
    assert_eq!(refusal(emil.choose_picture(me, b"not a picture".into()).await.unwrap_err()), ProblemCode::Refused);
    assert_eq!(anna.pictures().await.unwrap(), second);

    // Nobody chooses for somebody who can do it, and only administrators for somebody who cannot.
    let leo = emil.add_person("Leo").await.unwrap().id;
    assert_eq!(refusal(emil.choose_picture(her, picture(9, 9)).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna.remove_picture(me).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna.choose_picture(leo, picture(9, 9)).await.unwrap_err()), ProblemCode::NotAllowed);
    emil.choose_picture(leo, picture(9, 9)).await.unwrap();

    emil.remove_picture(me).await.unwrap();
    assert_eq!(anna.pictures().await.unwrap().iter().map(|picture| picture.person).collect::<Vec<_>>(), [leo]);
    assert_eq!(refusal(anna.picture(me).await.unwrap_err()), ProblemCode::NotFound);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_child_is_looked_after_until_it_has_an_account() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (me, her) = (emil.me().await.unwrap().person.id, anna.me().await.unwrap().person.id);
    let picture = || {
        let mut png = Vec::new();
        let picture = image::RgbImage::from_pixel(9, 9, image::Rgb([200, 30, 90]));
        picture.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        png
    };
    let not_allowed = |answer: Result<(), Error>| assert_eq!(refusal(answer.unwrap_err()), ProblemCode::NotAllowed);
    let summary = async |id| anna.people().await.unwrap().into_iter().find(|it| it.person.id == id);

    // Whoever adds somebody looks after them, and can share that.
    let leo = emil.add_person("Leo").await.unwrap().id;
    assert_eq!(summary(leo).await.unwrap().carers, [me]);
    not_allowed(anna.rename_person(leo, "Leon").await);
    not_allowed(anna.look_after(leo, vec![her]).await);
    assert_eq!(refusal(emil.look_after(leo, vec![me, leo]).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(summary(leo).await.unwrap().carers, [me]);
    emil.look_after(leo, vec![her, me]).await.unwrap();
    assert_eq!(summary(leo).await.unwrap().carers, [me, her]);
    anna.rename_person(leo, "Leo Müller").await.unwrap();
    anna.choose_picture(leo, picture()).await.unwrap();
    anna.set_birthday(leo, Some("2025-05-03".parse().unwrap())).await.unwrap();
    not_allowed(anna.invite(leo, false).await.map(drop));

    // Years later it is the same person who signs in, with everything there is about them.
    let link: HubLink = emil.invite(leo, false).await.unwrap().link.parse().unwrap();
    let found = FoundHub::from_link(&link).await.unwrap();
    let leos = found.sign_up(&link, form("leo", "Leo Müller", "blue tractor!")).await.unwrap();
    let who = leos.me().await.unwrap();
    assert_eq!((who.person.id, who.person.name.as_str(), who.role), (leo, "Leo Müller", Role::Member));
    assert_eq!(leos.pictures().await.unwrap().iter().map(|picture| picture.person).collect::<Vec<_>>(), [leo]);
    let born: String = sqlx::query_scalar("select birthday::text from people where id = $1")
        .bind(leo)
        .fetch_one(&mut hub.home().await)
        .await
        .unwrap();
    assert_eq!((born.as_str(), leos.people().await.unwrap().len()), ("2025-05-03", 3));

    // From then on nobody else decides for them, not even the owner.
    assert!(summary(leo).await.unwrap().carers.is_empty());
    for parent in [&emil, &anna] {
        not_allowed(parent.rename_person(leo, "Baby").await);
        not_allowed(parent.remove_picture(leo).await);
        not_allowed(parent.look_after(leo, vec![me]).await);
        not_allowed(parent.remove_person(leo).await);
    }
    leos.rename_person(leo, "Leo M.").await.unwrap();
    assert_eq!(emil.people().await.unwrap().iter().filter(|it| it.person.name == "Leo M.").count(), 1);

    // Somebody who was added by mistake goes again, and so does the way in.
    let twice = anna.add_person("Leo").await.unwrap().id;
    let link: HubLink = emil.invite(twice, false).await.unwrap().link.parse().unwrap();
    not_allowed(leos.remove_person(twice).await);
    anna.remove_person(twice).await.unwrap();
    assert!(summary(twice).await.is_none());
    assert_eq!(refusal(found.inspect(&link).await.unwrap_err()), ProblemCode::LinkNotValid);
    hub.running.stop().await.unwrap();
}

/// Several parts of the hub use what is private to an account, and none of them waits for the others.
#[tokio::test]
async fn what_is_private_is_never_opened_while_it_is_deleted() {
    let hub = TestHub::start().await;
    let homes = hub.running.private_homes().clone();
    for _ in 0..3 {
        let account = Uuid::now_v7();
        homes.open(account).await.unwrap().home.people().await.unwrap();
        let (_, removed, there, _) =
            tokio::join!(homes.open(account), homes.remove(account), homes.open_if_there(account), homes.open(account));
        removed.unwrap();
        there.unwrap();
        // Whoever comes afterwards does not bring it back.
        assert!(homes.open(account).await.is_err());
        assert!(!homes.is_there(account).await.unwrap() && homes.open_if_there(account).await.unwrap().is_none());
    }
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn parents_manage_the_account_of_a_child() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (me, her) = (emil.me().await.unwrap().person.id, anna.me().await.unwrap().person.id);
    let not_allowed = |answer: Result<(), Error>| assert_eq!(refusal(answer.unwrap_err()), ProblemCode::NotAllowed);
    let refused = |answer: Result<(), Error>| assert_eq!(refusal(answer.unwrap_err()), ProblemCode::Refused);
    let summary = async |id| emil.people().await.unwrap().into_iter().find(|it| it.person.id == id).unwrap();

    // Anna added Leo, so she goes on with it, although Emil made the invitation. Leo hears of it first.
    let leo = anna.add_person("Leo").await.unwrap().id;
    let link: HubLink = emil.invite(leo, true).await.unwrap().link.parse().unwrap();
    let found = FoundHub::from_link(&link).await.unwrap();
    assert_eq!(found.inspect(&link).await.unwrap().managed_by, ["Anna"]);
    let leos = found.sign_up(&link, form("leo", "Leo", "blue tractor!")).await.unwrap();
    assert_eq!(leos.me().await.unwrap().role, Role::Child);
    assert_eq!(summary(leo).await.carers, [her]);

    // She decides, and he has a say in what he is called. The owner of the hub does not come into it.
    anna.rename_person(leo, "Leo Müller").await.unwrap();
    leos.rename_person(leo, "Leo M.").await.unwrap();
    not_allowed(emil.rename_person(leo, "Baby").await);
    not_allowed(emil.password_link(leo).await.map(drop));
    not_allowed(emil.devices_of(leo).await.map(drop));
    not_allowed(emil.look_after(leo, vec![me]).await);
    let decides = async |who: &Session, person| {
        let known = who.people_in_photos().await.unwrap();
        known.iter().find(|known| known.person == person).unwrap().may_decide
    };
    assert_eq!((decides(&anna, leo).await, decides(&leos, leo).await, decides(&emil, leo).await), (true, false, false));
    assert_eq!((decides(&anna, her).await, decides(&anna, me).await), (true, false));

    // Nothing of that is up to him, and nobody makes him an administrator.
    not_allowed(leos.look_after(leo, vec![me]).await);
    not_allowed(leos.hand_over(leo).await);
    not_allowed(leos.password_link(leo).await.map(drop));
    refused(emil.change_role(leo, Role::Administrator).await);
    refused(emil.change_role(her, Role::Child).await);
    refused(anna.look_after(leo, vec![]).await);
    refused(anna.remove_person(leo).await);
    let teddy = leos.add_person("Teddy").await.unwrap().id;
    assert_eq!(summary(teddy).await.carers, [her]);
    assert_eq!(refusal(anna.look_after(teddy, vec![leo]).await.unwrap_err()), ProblemCode::NotFound);

    // She can end what a lost tablet still gets, and help when he has forgotten his password.
    let tablet = &anna.devices_of(leo).await.unwrap()[0];
    assert!(!tablet.current);
    anna.sign_out_device_of(leo, tablet.id).await.unwrap();
    assert!(leos.me().await.unwrap_err().is_signed_out());
    let link: HubLink = anna.password_link(leo).await.unwrap().link.parse().unwrap();
    let details = found.inspect(&link).await.unwrap();
    assert_eq!((details.purpose, details.username.as_deref()), (LinkPurpose::Recover, Some("leo")));
    let leos = found.sign_up(&link, form("leo", "Leo", "red tractor!")).await.unwrap();
    assert_eq!(leos.me().await.unwrap().role, Role::Child);

    // Both parents share it. If neither is there any more, the administrators step in.
    anna.look_after(leo, vec![her, me]).await.unwrap();
    emil.look_after(leo, vec![her]).await.unwrap();
    not_allowed(emil.devices_of(leo).await.map(drop));
    emil.remove_account(her).await.unwrap();
    assert_eq!(emil.devices_of(leo).await.unwrap().len(), 1);
    emil.look_after(leo, vec![me]).await.unwrap();

    // One day he is old enough. Nobody keeps a link that would still open his account.
    let link: HubLink = emil.password_link(leo).await.unwrap().link.parse().unwrap();
    assert!(found.inspect(&link).await.is_ok());
    emil.hand_over(leo).await.unwrap();
    assert_eq!(refusal(found.inspect(&link).await.unwrap_err()), ProblemCode::LinkNotValid);
    assert_eq!(leos.me().await.unwrap().role, Role::Member);
    assert!(summary(leo).await.carers.is_empty());
    not_allowed(emil.password_link(leo).await.map(drop));
    not_allowed(emil.look_after(leo, vec![me]).await);
    assert!(decides(&leos, leo).await);
    hub.running.stop().await.unwrap();
}
