//! Whether real services are still where the hub looks for them. This goes to the internet, so only
//! `cargo test -p hub-connectors -- --ignored --nocapture` runs it. Nobody signs in and nothing is registered there.

use super::*;

/// How a service lets in a program that it has never heard of.
async fn way_in(connectors: &Connectors, using: Use, address: &str) -> String {
    let State::SignIn { challenge } = connectors.used(using).now().state else { return "without a sign-in".into() };
    let reach = connectors.0.outside.reach(false);
    let manager = connectors.keeper(using).manager(&reach, address).await;
    let mut manager = match manager {
        Ok(manager) => manager,
        Err(error) => return format!("no way: {error}"),
    };
    match manager.resolve_metadata_from_challenge(challenge.as_deref()).await {
        Ok(found) => {
            let reads_pages = found.metadata.additional_fields.get("client_id_metadata_document_supported");
            let by_page = reads_pages == Some(&true.into());
            let by_request = found.metadata.registration_endpoint.is_some();
            format!("reads our page: {by_page}, registers us: {by_request}, at {}", found.metadata.token_endpoint)
        }
        Err(error) => format!("no way: {error}"),
    }
}

#[tokio::test]
#[ignore]
async fn the_known_services_are_there() {
    let (place, recovery, me) = (tempfile::tempdir().unwrap(), Key::generate().unwrap(), who(false));
    let connectors = start(&place, &recovery, (me.user, me.person), None);
    let mut gone = Vec::new();
    for known in find::known("") {
        let name = known.server.name.clone();
        let Way::Address { url, .. } = known.server.way else { panic!("{name} has no address") };
        let mut offers = connectors.look(me, &url).await.unwrap();
        let Offer { source, name: called, .. } = offers.remove(0);
        let new = NewConnector { source, name: called, answers: Answers::new(), audience: Audience::Private };
        let connector = connectors.add(me, new).await.unwrap();
        let way = way_in(&connectors, Use { user: me.user, connector: connector.id }, &url).await;
        println!("{name}: {:?}, {} tools, {way}", connector.state, connector.tools.len());
        let is_there = matches!(connector.state, ConnectorState::Ready | ConnectorState::SignIn { .. });
        if !is_there || way.starts_with("no way") {
            gone.push(name);
        }
    }
    assert!(gone.is_empty(), "{gone:?}");
}

#[tokio::test]
#[ignore]
async fn the_registry_knows_more_services() {
    let place = tempfile::tempdir().unwrap();
    let connectors = Connectors::open(Setup {
        safe: Safe::open(place.path().join("safe"), &Key::generate().unwrap()).unwrap(),
        is_in: Arc::new(|_, _| false),
        live: Live::default(),
        folder: place.path().join("connectors"),
        only_public: true,
        page: None,
        registry: REGISTRY.into(),
    });
    for text in ["weather", "calendar", "https://github.com/github/github-mcp-server"] {
        let found = connectors.as_ref().unwrap().look(who(false), text).await.unwrap();
        println!("{text}: {:#?}", found.iter().map(|offer| (&offer.name, &offer.place)).collect::<Vec<_>>());
        assert!(!found.is_empty(), "{text}");
    }
}
