//! Two devices on one computer that only know the code.

use hub_approval::{Allowed, ApprovalError, Request, Waiting};
use hub_protocol::{Bytes, HubKey, NewDevice, Place, Role, SignedIn};
use hub_reach::Reach;
use serde_json::json;

fn device() -> NewDevice {
    NewDevice {
        name: "Firefox on Linux".into(),
        platform: "browser".into(),
        public_key: Bytes(vec![4; 65]),
        away: Some(Bytes(vec![5; 32])),
    }
}

fn allowed() -> Allowed {
    let me = json!({
        "user_id": uuid(1), "username": "bob", "role": Role::Member, "device_id": uuid(2),
        "person": { "id": uuid(3), "name": "Bob" }, "hub": { "name": "Home", "claimed": true, "version": "1.0.0" },
    });
    let signed_in = json!({ "token": "secret", "wrapped_account_key": "AAAA", "me": me });
    let signed_in: SignedIn = serde_json::from_value(signed_in).unwrap();
    let place = Place { endpoint: [7; 32], relays: vec!["https://relay.example/".into()], addresses: vec![] };
    Allowed { hub: HubKey([6; 32]), place, signed_in, account_key: Bytes(vec![8; 32]) }
}

fn uuid(n: u8) -> String {
    format!("00000000-0000-0000-0000-0000000000{n:02}")
}

/// A port that nobody uses at the moment.
fn here() -> Reach {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    Reach::ThisComputer { port: socket.local_addr().unwrap().port() }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_types_the_code_lets_the_device_in() {
    for allows in [true, false] {
        let here = here();
        let waiting = Waiting::start(&here).await.unwrap();
        let code = waiting.code().to_uppercase().replace('-', " ");
        let new = tokio::spawn(async move {
            let asked = waiting.asked(&device()).await.unwrap();
            (asked.digits().to_owned(), asked.answer().await.unwrap())
        });
        let request = Request::find(&code, &here).await.unwrap();
        assert_eq!(request.device().name, "Firefox on Linux");
        let digits = request.digits().to_owned();
        assert!(digits.len() == 2 && digits.parse::<u8>().is_ok());
        if allows {
            request.allow(&allowed()).await.unwrap();
        } else {
            request.deny().await.unwrap();
        }
        let (shown, answer) = new.await.unwrap();
        assert_eq!(shown, digits);
        assert_eq!(answer.is_some(), allows);
        if let Some(answer) = answer {
            assert_eq!((answer.hub, &answer.place), (HubKey([6; 32]), &allowed().place));
            assert_eq!((&*answer.signed_in.token, &answer.account_key.0), ("secret", &vec![8; 32]));
        }
        // It was good for one time.
        assert!(matches!(Request::find(&code, &here).await, Err(ApprovalError::WrongCode)));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_code_finds_nobody() {
    let here = here();
    let waiting = Waiting::start(&here).await.unwrap();
    let code = waiting.code().to_owned();
    let new = tokio::spawn(async move { waiting.asked(&device()).await.map(drop) });
    let wrong = if code.starts_with('a') { "bbbb-bbbb" } else { "aaaa-aaaa" };
    assert!(matches!(Request::find(wrong, &here).await, Err(ApprovalError::WrongCode)));
    // That does not disturb the right one.
    let request = Request::find(&code, &here).await.unwrap();
    new.await.unwrap().unwrap();
    drop(request);
}
