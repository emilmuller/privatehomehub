//! Getting back into an account after losing the password or the devices, and that nobody else gets in that way.

mod common;

use std::{sync::Arc, time::Duration};

use common::{TestHub, family, family_with_leo, password_link, people::Person, refusal, role};
use hub_client::{
    Error, Hub, ItIsMe, Session,
    passkey::pretend::Pretend,
    protocol::{
        HubLink, ProblemCode,
        notices::WantNotices,
        recovery::{RecoveryContact, RecoveryFrom},
    },
};
use hub_live::Live;
use hub_server::{Config, Maintenance, WayBack};
use hub_vault::Vault;
use sqlx::{AssertSqlSafe, PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

/// The accounts of a hub, where time can go by faster.
struct Accounts {
    pool: PgPool,
    vault: Vault,
}

impl Accounts {
    async fn of(hub: &TestHub) -> Self {
        let pool = PgPoolOptions::new().connect_with(role(hub.folder.path(), "vault", "hub_vault")).await.unwrap();
        Self { vault: Vault::open(pool.clone(), "", Live::default()).await.unwrap(), pool }
    }

    async fn change(&self, sql: &str) {
        sqlx::query(AssertSqlSafe(sql)).execute(&self.pool).await.unwrap();
    }

    /// Nobody has just signed in any more.
    async fn some_minutes_go_by(&self) {
        self.change("update devices set confirmed_at = confirmed_at - interval '10 minutes'").await;
    }

    async fn all_hours_but_one_go_by(&self) {
        self.change("update recovery_codes set waited_hours = wait_hours - 1 where wait_hours > 0").await;
    }

    async fn another_hour_goes_by(&self) {
        self.vault.count_recovery_hour().await.unwrap();
        // The hub didn't count this one itself, so for a moment it still says what it has read before.
        tokio::time::sleep(Duration::from_millis(2200)).await;
    }
}

async fn found(hub: &TestHub) -> Hub {
    Hub::find(&hub.running.address.to_string()).await.unwrap()
}

async fn person(session: &Session) -> Uuid {
    session.me().await.unwrap().person.id
}

async fn told(session: &Session) -> Vec<String> {
    let notices = session.notices().await.unwrap().into_iter();
    notices.filter(|notice| notice.kind == "recovery:access").map(|notice| notice.title).collect()
}

/// Uses a code the way somebody does who types it in.
async fn back_in(hub: &Hub, code: &str, password: &str) -> Result<Session, Error> {
    let link = hub.link_of_code(code).await?;
    hub.get_back_in(&link, password.into(), true, None).await
}

fn is_the_same_account(one: &Session, other: &Session) -> bool {
    one.account_key().as_bytes() == other.account_key().as_bytes()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_code_opens_everything_again() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let found = found(&hub).await;
    let keeper = Arc::new(Pretend::default());
    anna.add_passkey(keeper.clone()).await.unwrap();
    anna.choose_code("4711").await.unwrap();

    // Only the newest one works.
    let earlier = anna.new_recovery_code().await.unwrap();
    let kept = anna.new_recovery_code().await.unwrap();
    assert!(kept.opens_at.is_none() && anna.recovery().await.unwrap().code.is_some());
    let gone = back_in(&found, &earlier.code, "a new password").await;
    assert_eq!(refusal(gone.err().unwrap()), ProblemCode::LinkNotValid);
    let first = kept.code.chars().next().unwrap();
    let mistyped = kept.code.replacen(first, if first == '2' { "3" } else { "2" }, 1);
    let mistyped = back_in(&found, &mistyped, "a new password").await;
    assert!(matches!(mistyped, Err(Error::NotARecoveryCode)));

    // It says whose account it is, also as a link.
    let link: HubLink = kept.link.parse().unwrap();
    let details = found.inspect(&link).await.unwrap();
    assert_eq!(details.username.as_deref(), Some("anna"));
    // A link that somebody used without the code would lose everything that is private.
    let careless = found.sign_up(&link, common::form("", "", "a new password")).await;
    assert_eq!(refusal(careless.err().unwrap()), ProblemCode::BadRequest);

    let saved = anna.save();
    let back = found.get_back_in(&link, "a new password".into(), true, Some(&saved)).await.unwrap();
    assert!(is_the_same_account(&back, &anna));
    // It is still the same device, with its PIN. All others are signed out, and the passkey still works.
    assert_eq!(back.devices().await.unwrap().len(), 1);
    back.lock().await.unwrap();
    let back = found.sign_in_with_code(&back.save().locked(), "4711").await.unwrap();
    assert!(is_the_same_account(&found.sign_in_with_passkey(keeper, &[], None).await.unwrap(), &back));
    assert!(matches!(found.sign_in("anna", "battery staple").await, Err(Error::WrongPassword)));
    assert!(is_the_same_account(&found.sign_in("anna", "a new password").await.unwrap(), &back));

    // It works once.
    assert!(back.recovery().await.unwrap().code.is_none());
    let twice = back_in(&found, &kept.code, "somebody else's idea").await;
    assert_eq!(refusal(twice.err().unwrap()), ProblemCode::LinkNotValid);
    emil.me().await.unwrap();
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_finds_a_device_open_cannot_come_back_later() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let (found, accounts) = (found(&hub).await, Accounts::of(&hub).await);
    let annas = person(&anna).await;
    let kept = emil.new_recovery_code().await.unwrap();
    accounts.some_minutes_go_by().await;

    // None of what would let somebody in later works any more, until he shows that it is him.
    let needs_him = |answer: Result<(), Error>| matches!(answer, Err(Error::ConfirmFirst));
    let keeper = Arc::new(Pretend::default());
    assert!(needs_him(emil.add_passkey(keeper.clone()).await.map(drop)));
    assert!(needs_him(emil.choose_emergency_contact(annas, 14).await));
    for wrong in ["wrong horse", "battery staple"] {
        assert!(matches!(emil.confirm(ItIsMe::Password(wrong.into())).await, Err(Error::WrongPassword)));
    }
    assert!(needs_him(emil.add_passkey(keeper.clone()).await.map(drop)));
    emil.confirm(ItIsMe::Password("correct horse".into())).await.unwrap();
    emil.add_passkey(keeper.clone()).await.unwrap();
    emil.choose_emergency_contact(annas, 14).await.unwrap();
    // A PIN is only good enough for coming in on this device.
    emil.choose_code("4711").await.unwrap();
    emil.lock().await.unwrap();
    let emil = found.sign_in_with_code(&emil.save().locked(), "4711").await.unwrap();
    assert!(needs_him(emil.add_passkey(Arc::new(Pretend::default())).await.map(drop)));
    emil.confirm(ItIsMe::Passkey(keeper)).await.unwrap();
    emil.confirm(ItIsMe::RecoveryCode(kept.code.clone())).await.unwrap();
    accounts.some_minutes_go_by().await;

    // A code that somebody makes there takes a day, and he hears of it, whatever they do about that.
    let theirs = emil.new_recovery_code().await.unwrap();
    assert!(theirs.opens_at.is_some());
    let recovery = emil.recovery().await.unwrap();
    assert!(recovery.code.is_some());
    assert!(matches!(&recovery.requests[..], [one] if matches!(one.from, RecoveryFrom::Device { .. })));
    let want = WantNotices { kind: "recovery:access".into(), wanted: false, because: None };
    emil.want_notices(&want).await.unwrap();
    assert!(told(&emil).await[0].starts_with("A recovery code was created on"));
    accounts.all_hours_but_one_go_by().await;
    let link = found.link_of_code(&theirs.code).await.unwrap();
    let details = found.inspect(&link).await.unwrap().recovery.unwrap();
    assert!(details.opens_at.is_some() && details.wrapped_account_key.is_none());
    assert!(back_in(&found, &theirs.code, "somebody else's idea").await.is_err());
    assert!(emil.confirm(ItIsMe::RecoveryCode(theirs.code.clone())).await.is_err());
    // Nobody else can deny it.
    let request = recovery.requests[0].id;
    assert!(anna.deny_recovery(request).await.unwrap_err().is_not_found());
    emil.deny_recovery(request).await.unwrap();
    accounts.another_hour_goes_by().await;
    let denied = back_in(&found, &theirs.code, "somebody else's idea").await;
    assert_eq!(refusal(denied.err().unwrap()), ProblemCode::LinkNotValid);
    assert!(told(&emil).await.is_empty());

    // If it was him, he can use it. The one that he keeps was never in danger.
    let his = emil.new_recovery_code().await.unwrap();
    accounts.all_hours_but_one_go_by().await;
    accounts.another_hour_goes_by().await;
    emil.change_password(ItIsMe::RecoveryCode(his.code.clone()), "a new password", false).await.unwrap();
    assert!(emil.change_password(ItIsMe::RecoveryCode(his.code), "once more", false).await.is_err());
    assert!(is_the_same_account(&back_in(&found, &kept.code, "yet another password").await.unwrap(), &emil));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contact_helps_somebody_back_in() {
    let hub = TestHub::start().await;
    let folder = tempfile::tempdir().unwrap();
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (found, accounts) = (found(&hub).await, Accounts::of(&hub).await);
    let (emils, annas) = (person(&emil).await, person(&anna).await);
    let open = (Person::open(&emil, folder.path()).await, Person::open(&anna, folder.path()).await);
    open.0.knows(2).await;

    // Not every wait is long enough to notice.
    assert!(emil.choose_recovery_contact(annas, 0).await.is_err());
    assert!(emil.choose_recovery_contact(emils, 1).await.is_err());
    emil.choose_recovery_contact(annas, 3).await.unwrap();
    let mine = emil.recovery().await.unwrap();
    assert!(matches!(&mine.contacts[..], [one] if one.person == annas && one.days == 3 && one.sealed_share.is_none()));
    let of_emil = |all: Vec<RecoveryContact>| all.into_iter().find(|one| one.person == emils).unwrap();
    let whom = of_emil(anna.recovery().await.unwrap().chosen_by);
    assert!(leo.recovery().await.unwrap().chosen_by.is_empty());
    // What she keeps opens for nobody else.
    assert!(matches!(leo.give_recovery_code(&whom).await, Err(Error::Protocol)));

    // He hears that she made one, and it only works after those days.
    let given = anna.give_recovery_code(&whom).await.unwrap();
    assert!(given.opens_at.is_some());
    assert_eq!(told(&emil).await, ["Anna created a recovery code for your account"]);
    accounts.all_hours_but_one_go_by().await;
    let link: HubLink = given.link.parse().unwrap();
    let details = found.inspect(&link).await.unwrap().recovery.unwrap();
    assert!(details.wrapped_account_key.is_none() && details.wrapped_share.is_none());
    assert!(back_in(&found, &given.code, "a new password").await.is_err());
    assert!(told(&anna).await.is_empty());
    accounts.another_hour_goes_by().await;
    assert_eq!(told(&anna).await, ["The recovery code for Emil Müller works now"]);
    let back = back_in(&found, &given.code, "a new password").await.unwrap();
    assert!(is_the_same_account(&back, &emil));
    assert!(emil.me().await.unwrap_err().is_signed_out());
    assert!(told(&back).await.is_empty() && told(&anna).await.is_empty());

    // She can do it again. If he signs in with his password after all, nobody needs it any more.
    let again = anna.give_recovery_code(&whom).await.unwrap();
    back.change_password(ItIsMe::Password("a new password".into()), "one that he remembers", false).await.unwrap();
    assert!(found.inspect(&again.link.parse().unwrap()).await.is_err());
    // Neither does she need his approval to end it, nor he hers.
    let last = anna.give_recovery_code(&whom).await.unwrap();
    anna.remove_recovery_contact(emils).await.unwrap();
    assert!(found.inspect(&last.link.parse().unwrap()).await.is_err());
    assert!(back.recovery().await.unwrap().contacts.is_empty());
    assert_eq!(refusal(anna.give_recovery_code(&whom).await.err().unwrap()), ProblemCode::NotFound);

    // Whoever starts over cannot open any more what others gave them.
    back.choose_recovery_contact(annas, 1).await.unwrap();
    let link = password_link(&hub, "anna").await;
    let anna = found.sign_up(&link, common::form("", "", "a new password")).await.unwrap();
    assert!(back.recovery().await.unwrap().contacts.is_empty());
    assert!(anna.recovery().await.unwrap().chosen_by.is_empty());
    drop(open);
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_computer_of_the_hub_opens_nobody_elses_account() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let found = found(&hub).await;
    let accounts = Accounts::of(&hub).await;
    let mia = emil.add_person("Mia").await.unwrap();
    let link: HubLink = emil.invite(mia.id, true).await.unwrap().link.parse().unwrap();
    found.sign_up(&link, common::form("mia", "Mia", "a unicorn")).await.unwrap();

    let maintenance = Maintenance::open(&Config { listen: hub.running.address, ..hub.config.clone() }).await.unwrap();
    assert!(maintenance.recover("nobody").await.is_err());
    // Anna is an adult.
    assert!(matches!(maintenance.recover("Anna").await.unwrap(), WayBack::OnlyTheirs));
    // The parents of a child can do the same in the app.
    let WayBack::Link(link) = maintenance.recover("mia").await.unwrap() else { panic!("Mia is a child") };
    let mia = found.sign_up(&link, common::form("", "", "a dinosaur")).await.unwrap();
    assert_eq!(mia.me().await.unwrap().person.name, "Mia");

    // The owner hears of it, and it takes days.
    let WayBack::Code { code, hours } = maintenance.recover("emil").await.unwrap() else { panic!("Emil is the owner") };
    maintenance.close().await.unwrap();
    assert_eq!(hours, 72);
    assert_eq!(told(&emil).await, ["A recovery code for your account was created on the hub's computer"]);
    accounts.all_hours_but_one_go_by().await;
    assert!(back_in(&found, &code, "a new password").await.is_err());
    accounts.another_hour_goes_by().await;

    // Nobody at that computer has the account key, so there is a new one.
    let back = back_in(&found, &code, "a new password").await.unwrap();
    assert_eq!(back.me().await.unwrap().username, "emil");
    assert!(!is_the_same_account(&back, &emil));
    assert!(emil.me().await.unwrap_err().is_signed_out());
    anna.me().await.unwrap();
    hub.running.stop().await.unwrap();
}

/// The owner can make a new account for anybody. It must not show what others shared with that person, or it would be a way
/// into everything.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_account_gets_into_groups_once_somebody_there_confirms_it() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (emils, annas, leos) = (person(&emil).await, person(&anna).await, person(&leo).await);
    let club = anna.choose_people(Some("Book club".into()), vec![leos]).await.unwrap().id;
    let all = anna.choose_people(None, vec![emils, leos]).await.unwrap().id;
    let old_key = anna.account_key().as_bytes().to_vec();

    // Whoever is locked out for good gets another account with the same username, and the old one stays.
    emil.remove_account(annas).await.unwrap();
    let link: HubLink = emil.invite(annas, false).await.unwrap().link.parse().unwrap();
    let found = found(&hub).await;
    let taken = found.sign_up(&link, common::form("leo", "", "a new password")).await;
    assert_eq!(refusal(taken.err().unwrap()), ProblemCode::UsernameTaken);
    let new = found.sign_up(&link, common::form("anna", "Anna", "a new password")).await.unwrap();
    assert!(new.me().await.unwrap().person.id == annas && new.account_key().as_bytes()[..] != old_key[..]);
    let summary = emil.people().await.unwrap().into_iter().find(|one| one.person.id == annas).unwrap();
    assert!(summary.account.is_some() && summary.removed.is_some());

    // She sees nothing of what was shared with her, and the others hear why.
    assert!(new.circles().await.unwrap().is_empty());
    let seen = leo.circles().await.unwrap().into_iter().find(|one| one.id == club).unwrap();
    assert_eq!((seen.people, seen.waiting), (vec![leos], vec![annas]));
    assert_eq!(told(&leo).await, ["Anna has a new account"]);
    assert_eq!(told(&new).await, Vec::<String>::new());
    assert!(new.notices().await.unwrap().iter().any(|notice| notice.title == "You have a new account"));
    // What the two of them share from now on is not for her as well.
    assert_ne!(leo.choose_people(None, vec![emils]).await.unwrap().id, all);

    // The owner can only say it for what he is in himself.
    assert!(new.vouch_for(annas).await.unwrap_err().is_not_found());
    emil.vouch_for(annas).await.unwrap();
    let ids = async |session: &Session| -> Vec<Uuid> {
        session.circles().await.unwrap().into_iter().map(|circle| circle.id).collect()
    };
    assert_eq!(ids(&new).await, [all]);
    let hub = hub.restart().await;
    let found = Hub::find(&hub.running.address.to_string()).await.unwrap();
    let emil = found.sign_in("emil", "correct horse").await.unwrap();
    let leo = found.sign_in("leo", "paper clips").await.unwrap();
    let new = found.sign_in("anna", "a new password").await.unwrap();
    assert_eq!(ids(&new).await, [all]);
    leo.vouch_for(annas).await.unwrap();
    assert!(ids(&new).await.contains(&club) && told(&leo).await.is_empty());

    // She finds her old password after all. That is another account again.
    emil.restore_account(annas).await.unwrap();
    assert!(new.me().await.unwrap_err().is_signed_out());
    let old = found.sign_in("anna", "battery staple").await.unwrap();
    assert!(old.account_key().as_bytes()[..] == old_key[..] && ids(&old).await.is_empty());
    emil.vouch_for(annas).await.unwrap();
    assert_eq!(ids(&old).await, [all]);
    // An account that was only removed for a while is in everything as before.
    emil.remove_account(annas).await.unwrap();
    emil.restore_account(annas).await.unwrap();
    let old = found.sign_in("anna", "battery staple").await.unwrap();
    assert_eq!(ids(&old).await, [all]);
    // The other way round, she has what nobody has confirmed for the other account since.
    emil.restore_account(annas).await.unwrap();
    let new = found.sign_in("anna", "a new password").await.unwrap();
    assert_eq!(ids(&new).await, [club]);
    hub.running.stop().await.unwrap();
}

/// Somebody can be in groups before they have an account, and an administrator can make the first one for them too.
#[tokio::test(flavor = "multi_thread")]
async fn only_adults_confirm_that_an_account_is_really_somebodys() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let annas = person(&anna).await;
    let found = found(&hub).await;
    let mias = emil.add_person("Mia").await.unwrap().id;
    let link: HubLink = emil.invite(mias, true).await.unwrap().link.parse().unwrap();
    let mia = found.sign_up(&link, common::form("mia", "Mia", "a unicorn")).await.unwrap();
    let leos = emil.add_person("Leo").await.unwrap().id;
    let surprise = anna.choose_people(Some("Surprise".into()), vec![mias, leos]).await.unwrap().id;
    let boat = emil.choose_people(Some("Boat".into()), vec![annas, leos]).await.unwrap().id;

    // Emil sees what is in his own groups anyway.
    let link: HubLink = emil.invite(leos, false).await.unwrap().link.parse().unwrap();
    let leo = found.sign_up(&link, common::form("leo", "Leo", "paper clips")).await.unwrap();
    let ids = async |session: &Session| -> Vec<Uuid> {
        session.circles().await.unwrap().into_iter().map(|circle| circle.id).collect()
    };
    assert_eq!(ids(&leo).await, [boat]);
    assert_eq!(told(&anna).await, ["Leo has a new account"]);
    assert_eq!((told(&mia).await, told(&emil).await), (vec![], vec![]));

    // A child is easier to fool, and adding him again would say the same.
    let everybody = vec![annas, mias, leos];
    assert_eq!(refusal(mia.vouch_for(leos).await.unwrap_err()), ProblemCode::NotAllowed);
    let adds = mia.change_circle(surprise, "Surprise".into(), everybody.clone()).await;
    assert_eq!(refusal(adds.unwrap_err()), ProblemCode::NotAllowed);
    // She can change the rest.
    let changed = mia.change_circle(surprise, "Big surprise".into(), vec![annas, mias]).await.unwrap();
    assert_eq!(changed.waiting, [leos]);
    assert_eq!(ids(&leo).await, [boat]);

    anna.change_circle(surprise, "Big surprise".into(), everybody).await.unwrap();
    assert!(ids(&leo).await.contains(&surprise) && told(&anna).await.is_empty());
    hub.running.stop().await.unwrap();
}
