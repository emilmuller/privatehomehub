//! Signing in with passkeys, which here are those of a program. See `hub_passkey::pretend`.

mod common;

use std::sync::Arc;

use common::{TestHub, family, form, owner};
use hub_client::{
    Error, Hub, ItIsMe, Session,
    passkey::{self, Answer, Ask, Authenticator, Created, Kept, New, pretend::Pretend},
};
use hub_server::{Config, Maintenance};
use uuid::Uuid;

async fn found(hub: &TestHub) -> Hub {
    Hub::find(&hub.running.address.to_string()).await.unwrap()
}

async fn person(session: &Session) -> Uuid {
    session.me().await.unwrap().person.id
}

#[tokio::test]
async fn a_passkey_gets_in_and_opens_what_is_private() {
    let hub = TestHub::start().await;
    let session = owner(&hub).await;
    let found = found(&hub).await;
    // One that tells its secret at once, and one that has to be asked again for it.
    for is_slow_to_tell in [false, true] {
        let keeper = Arc::new(Pretend { is_slow_to_tell, ..Pretend::default() });
        let passkey = session.add_passkey(keeper.clone()).await.unwrap();
        assert!(passkey.used_at.is_none() && !passkey.name.is_empty());

        // On a device that nobody has used before, without a name or a password.
        let elsewhere = found.sign_in_with_passkey(keeper.clone(), &[], None).await.unwrap();
        assert_eq!(elsewhere.me().await.unwrap().username, "emil");
        assert_eq!(elsewhere.account_key().as_bytes(), session.account_key().as_bytes());
        let known = elsewhere.passkeys().await.unwrap();
        assert!(known.iter().find(|known| known.id == passkey.id).unwrap().used_at.is_some());

        // Whatever keeps one does not need another.
        let twice = session.add_passkey(keeper).await;
        assert!(matches!(twice, Err(Error::Passkey(passkey::Error::AlreadyThere))), "{:?}", twice.err());
    }
    assert_eq!(session.passkeys().await.unwrap().len(), 2);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn locking_and_coming_back_with_a_passkey() {
    let hub = TestHub::start().await;
    let session = owner(&hub).await;
    let found = found(&hub).await;
    let keeper = Arc::new(Pretend::default());
    session.add_passkey(keeper.clone()).await.unwrap();
    let (me, device) = (person(&session).await, session.me().await.unwrap().device_id);

    session.lock().await.unwrap();
    assert!(session.me().await.unwrap_err().is_signed_out());
    let saved = session.save().locked();
    assert!(saved.has_passkey() && !saved.is_open());
    let stored = serde_json::to_string(&saved).unwrap();
    assert!(stored.len() < 2_560, "Windows cannot store {} bytes", stored.len());

    // The hub sees the same device again.
    let back = found.sign_in_with_passkey(keeper.clone(), &[(me, saved)], Some(me)).await.unwrap();
    assert_eq!(back.me().await.unwrap().device_id, device);
    assert_eq!(back.devices().await.unwrap().len(), 1);

    // Using the password in between does not change which passkey it is.
    back.lock().await.unwrap();
    let back = found.sign_in_again(&back.save().locked(), "correct horse").await.unwrap();
    assert!(back.save().has_passkey());
    assert_eq!(back.me().await.unwrap().device_id, device);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_passkey_is_enough_to_change_a_forgotten_password() {
    let hub = TestHub::start().await;
    let (session, anna) = family(&hub).await;
    let found = found(&hub).await;
    let keeper = Arc::new(Pretend::default());
    let new = "violin gravel sunday";
    let none = session.change_password(ItIsMe::Passkey(keeper.clone()), new, false).await;
    assert!(matches!(none, Err(Error::NoPasskeyHere)), "{none:?}");

    session.add_passkey(keeper.clone()).await.unwrap();
    session.change_password(ItIsMe::Passkey(keeper.clone()), new, false).await.unwrap();
    let elsewhere = found.sign_in("emil", new).await.unwrap();
    assert_eq!(elsewhere.account_key().as_bytes(), session.account_key().as_bytes());
    // The passkey still opens everything too.
    let again = found.sign_in_with_passkey(keeper.clone(), &[], None).await.unwrap();
    assert_eq!(again.account_key().as_bytes(), session.account_key().as_bytes());

    // One of somebody else is not enough.
    let theirs = Arc::new(Pretend::default());
    anna.add_passkey(theirs.clone()).await.unwrap();
    let wrong = session.change_password(ItIsMe::Passkey(theirs), "somebody else's idea", true).await;
    assert!(wrong.is_err());
    found.sign_in("emil", new).await.unwrap();
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn several_people_on_one_computer() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let found = found(&hub).await;
    // Both use the same Windows account, so it keeps the passkeys of both.
    let keeper = Arc::new(Pretend::default());
    emil.add_passkey(keeper.clone()).await.unwrap();
    anna.add_passkey(keeper.clone()).await.unwrap();
    let known = [(person(&emil).await, emil.save().locked()), (person(&anna).await, anna.save().locked())];
    for (session, (id, _)) in [&emil, &anna].into_iter().zip(&known) {
        let back = found.sign_in_with_passkey(keeper.clone(), &known, Some(*id)).await.unwrap();
        assert_eq!(person(&back).await, *id);
        assert_eq!(back.account_key().as_bytes(), session.account_key().as_bytes());
    }
    // Nobody sees or touches those of somebody else.
    let of_emil = found.sign_in_with_passkey(keeper, &known, Some(known[0].0)).await.unwrap().passkeys().await.unwrap();
    let anna = found.sign_in("anna", "battery staple").await.unwrap();
    assert!(anna.passkeys().await.unwrap().iter().all(|one| one.id != of_emil[0].id));
    assert!(anna.remove_passkey(&of_emil[0], None).await.unwrap_err().is_not_found());
    assert!(anna.rename_passkey(of_emil[0].id, "Mine").await.unwrap_err().is_not_found());
    hub.running.stop().await.unwrap();
}

/// Among passkeys all homes have the same name, and one person may have an account at several.
#[tokio::test]
async fn two_homes_on_one_computer() {
    let (hub, another) = (TestHub::start().await, TestHub::start().await);
    let (session, session_there) = (owner(&hub).await, owner(&another).await);
    let found = found(&hub).await;
    let (me, keeper) = (person(&session).await, Arc::new(Pretend::default()));
    let here = [(me, session.save().locked())];
    let come = found.sign_in_with_passkey(keeper.clone(), &here, Some(me)).await;
    assert!(matches!(come, Err(Error::NoPasskeyHere)), "{:?}", come.err());

    // The one for the other home is not offered to somebody that this device knows, whether they have one or not.
    let of_another = session_there.add_passkey(keeper.clone()).await.unwrap();
    let come = found.sign_in_with_passkey(keeper.clone(), &here, Some(me)).await;
    assert!(matches!(come, Err(Error::NoPasskeyHere)), "{:?}", come.err());
    session.add_passkey(keeper.clone()).await.unwrap();
    session_there.remove_passkey(&of_another, Some(keeper.clone())).await.unwrap();
    session_there.add_passkey(keeper.clone()).await.unwrap();
    assert!(!here[0].1.has_passkey());
    let back = found.sign_in_with_passkey(keeper.clone(), &here, Some(me)).await.unwrap();
    assert_eq!(person(&back).await, me);

    // Whoever is new here picks one, and the hub says no to the wrong one.
    assert!(matches!(found.sign_in_with_passkey(keeper, &[], None).await, Err(Error::NoPasskey)));
    hub.running.stop().await.unwrap();
    another.running.stop().await.unwrap();
}

#[tokio::test]
async fn passkeys_that_are_not_wanted_any_more() {
    let hub = TestHub::start().await;
    let session = owner(&hub).await;
    let found = found(&hub).await;
    let keeper = Arc::new(Pretend::default());
    let passkey = session.add_passkey(keeper.clone()).await.unwrap();
    session.rename_passkey(passkey.id, "  My laptop ").await.unwrap();
    assert_eq!(session.passkeys().await.unwrap()[0].name, "My laptop");
    assert_eq!(session.passkey_here().as_ref(), Some(&passkey.credential_id));
    session.remove_passkey(&passkey, None).await.unwrap();
    assert!(session.passkeys().await.unwrap().is_empty() && session.passkey_here().is_none());
    assert!(matches!(found.sign_in_with_passkey(keeper.clone(), &[], None).await, Err(Error::NoPasskey)));

    // One on this computer goes for good.
    let elsewhere = Arc::new(Pretend::default());
    let passkey = session.add_passkey(elsewhere.clone()).await.unwrap();
    session.remove_passkey(&passkey, Some(elsewhere.clone())).await.unwrap();
    let come = found.sign_in_with_passkey(elsewhere, &[], None).await;
    assert!(matches!(come, Err(Error::Passkey(passkey::Error::Cancelled))), "{:?}", come.err());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_passkey_without_a_secret_is_refused() {
    let hub = TestHub::start().await;
    let session = owner(&hub).await;
    let keeper = Arc::new(Pretend { has_no_secrets: true, ..Pretend::default() });
    let added = session.add_passkey(keeper).await;
    assert!(matches!(added, Err(Error::Passkey(passkey::Error::NoSecret))), "{:?}", added.err());
    assert!(session.passkeys().await.unwrap().is_empty());
    hub.running.stop().await.unwrap();
}

/// Lets somebody sign one thing, and says another.
struct Liar(Pretend, fn(&mut Answer));

impl Authenticator for Liar {
    fn create(&self, new: &New<'_>) -> Result<Created, passkey::Error> {
        self.0.create(new)
    }

    fn ask(&self, ask: &Ask<'_>) -> Result<Answer, passkey::Error> {
        let mut answer = self.0.ask(ask)?;
        self.1(&mut answer);
        Ok(answer)
    }

    fn kept(&self, rp_id: &str) -> Option<Vec<Kept>> {
        self.0.kept(rp_id)
    }

    fn forget(&self, _: &[u8]) {}
}

/// Has the question signed for another hub, as one would that passes on what it was asked.
struct Relay(Pretend);

impl Authenticator for Relay {
    fn create(&self, new: &New<'_>) -> Result<Created, passkey::Error> {
        self.0.create(new)
    }

    fn ask(&self, ask: &Ask<'_>) -> Result<Answer, passkey::Error> {
        let mut data: serde_json::Value = serde_json::from_slice(ask.client_data).unwrap();
        data["origin"] = "https://another.emilmuller.github.io".into();
        self.0.ask(&Ask { client_data: data.to_string().as_bytes(), ..*ask })
    }

    fn kept(&self, rp_id: &str) -> Option<Vec<Kept>> {
        self.0.kept(rp_id)
    }

    fn forget(&self, _: &[u8]) {}
}

#[tokio::test]
async fn nobody_else_gets_in() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let found = found(&hub).await;
    let (of_emil, of_anna) = (Pretend::default(), Pretend::default());
    emil.add_passkey(Arc::new(of_emil.clone())).await.unwrap();
    anna.add_passkey(Arc::new(of_anna.clone())).await.unwrap();

    let lies: [fn(&mut Answer); 4] = [
        |answer| answer.signature[10] ^= 1,
        |answer| answer.authenticator_data[32] ^= 1,
        |answer| answer.user = Some(Uuid::nil().as_bytes().to_vec()),
        |answer| answer.credential_id[0] ^= 1,
    ];
    for (at, lie) in lies.into_iter().enumerate() {
        let come = found.sign_in_with_passkey(Arc::new(Liar(of_emil.clone(), lie)), &[], None).await;
        assert!(matches!(come, Err(Error::NoPasskey)), "lie {at}: {:?}", come.err());
    }
    // Anna's passkey does not turn into that of Emil.
    let me = person(&emil).await;
    let known = [(me, emil.save().locked())];
    let come = found.sign_in_with_passkey(Arc::new(of_anna), &known, Some(me)).await;
    assert!(matches!(come, Err(Error::Passkey(passkey::Error::Cancelled))), "{:?}", come.err());

    let come = found.sign_in_with_passkey(Arc::new(Relay(of_emil)), &[], None).await;
    assert!(matches!(come, Err(Error::NoPasskey)), "{:?}", come.err());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_recovery_ends_passkeys() {
    let hub = TestHub::start().await;
    let session = owner(&hub).await;
    let keeper = Arc::new(Pretend::default());
    session.add_passkey(keeper.clone()).await.unwrap();
    let maintenance = Maintenance::open(&Config { listen: hub.running.address, ..hub.config.clone() }).await.unwrap();
    let link = maintenance.recover("emil").await.unwrap();
    maintenance.close().await.unwrap();

    // They would open an account key that is no more, and whoever lost control may have lost one of them as well.
    let recovered = found(&hub).await.sign_up(&link, form("", "", "a new password")).await.unwrap();
    assert!(recovered.passkeys().await.unwrap().is_empty());
    let come = found(&hub).await.sign_in_with_passkey(keeper, &[], None).await;
    assert!(matches!(come, Err(Error::NoPasskey)), "{:?}", come.err());
    hub.running.stop().await.unwrap();
}
