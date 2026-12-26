//! What people want that the hub cannot do yet: who sees it, and how it gets to GitHub and back.

mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::get,
};
use common::{TestHub, family, owner};
use hub_client::{
    Session,
    protocol::{
        Audience, Location,
        features::{EditFeature, FeatureRequest, FeatureState, NewIssue, OnGitHub, private_in},
        homes::THINGS,
        notices::{Does, PressNotice, TakeBack},
    },
};
use serde_json::{Value, json};

fn vacuum(audience: Audience) -> EditFeature {
    EditFeature {
        title: "Start the robot vacuum".into(),
        missing: "The hub can't control vacuums.".into(),
        idea: "A button on the page Smart home & a time.".into(),
        audience,
    }
}

async fn titles(session: &Session) -> Vec<String> {
    session.features().await.unwrap().requests.into_iter().map(|request| request.title).collect()
}

/// Until it is as somebody expects.
async fn until(session: &Session, is_it: impl Fn(&FeatureRequest) -> bool) -> FeatureRequest {
    for _ in 0..200 {
        if let Some(request) = session.features().await.unwrap().requests.into_iter().find(&is_it) {
            return request;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("It stays as it is: {:?}", session.features().await.unwrap())
}

#[tokio::test]
async fn a_request_is_for_those_who_may_see_it() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let own = emil.add_feature(&vacuum(Audience::Private)).await.unwrap();
    assert_eq!((own.state, own.reasons.len(), own.on_github.clone()), (FeatureState::Open, 1, None));
    assert_eq!(own.reasons[0].person, Some(emil.me().await.unwrap().person.id));
    assert_eq!((titles(&emil).await, titles(&anna).await), (vec![own.title.clone()], vec![]));
    assert!(anna.feature(own.id).await.is_err());
    assert!(anna.remove_feature(own.id).await.is_err());

    // The same once more is one more reason for it.
    let again = emil.add_feature(&vacuum(Audience::Private)).await.unwrap();
    assert_eq!((again.id, again.reasons.len()), (own.id, 2));

    emil.show_to(THINGS, &own.id.to_string(), Audience::Home).await.unwrap();
    let seen = anna.feature(own.id).await.unwrap();
    assert_eq!((seen.audience, seen.reasons.len(), seen.missing), (Audience::Home, 2, own.missing.clone()));

    // Whatever somebody does to it can be taken back.
    let before = emil.feature(own.id).await.unwrap();
    anna.settle_feature(own.id, FeatureState::Done).await.unwrap();
    let edit = EditFeature { title: "Vacuum".into(), missing: String::new(), ..EditFeature::default() };
    assert_eq!(emil.change_feature(own.id, &edit).await.unwrap().title, "Vacuum");
    emil.remove_feature(own.id).await.unwrap();
    assert!(titles(&anna).await.is_empty());
    assert_eq!(emil.restore_feature(&before).await.unwrap(), before);
    assert_eq!(anna.feature(own.id).await.unwrap(), before);
}

type Issues = Arc<Mutex<Vec<Value>>>;

/// Has the issues of one project, like GitHub.
async fn pretend_github() -> (String, Issues) {
    async fn all(State(issues): State<Issues>) -> Json<Value> {
        Json(json!(*issues.lock().unwrap()))
    }
    async fn one(State(issues): State<Issues>, Path(number): Path<u64>) -> Result<Json<Value>, StatusCode> {
        let issues = issues.lock().unwrap();
        issues.iter().find(|issue| issue["number"] == number).cloned().map(Json).ok_or(StatusCode::NOT_FOUND)
    }
    let issues = Issues::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/repos/anna/homehub/issues", get(all))
        .route("/repos/anna/homehub/issues/{number}", get(one))
        .with_state(issues.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (address, issues)
}

#[tokio::test]
async fn a_person_takes_it_to_github_and_hears_when_it_is_built() {
    let (address, issues) = pretend_github().await;
    let hub = TestHub::start_with(|config| {
        config.updates_from = Some("https://github.com/anna/homehub".into());
        config.issue_service = Some(address);
    })
    .await;
    let emil = owner(&hub).await;
    let home =
        Location { address: "Storgata 12, 0155 Oslo, Norway".into(), latitude: 59.9, longitude: 10.7, country: None };
    emil.set_location(&home).await.unwrap();
    assert_eq!(emil.features().await.unwrap().repository.as_deref(), Some("anna/homehub"));
    let request = emil.add_feature(&vacuum(Audience::Private)).await.unwrap();

    // They see exactly what would be there, and what is private in what they add.
    let draft = emil.issue_draft(request.id).await.unwrap();
    assert!(draft.body.contains(&request.missing) && draft.body.contains(&request.idea), "{}", draft.body);
    assert!(private_in(&draft.body, &draft.private).is_empty(), "{:?}", draft.private);
    let words = private_in("Emil wants it in Storgata", &draft.private);
    assert_eq!(words.iter().map(|private| private.word.as_str()).collect::<Vec<_>>(), ["Emil", "Storgata"]);

    issues.lock().unwrap().extend([
        json!({ "number": 3, "title": "Robot vacuums on a schedule", "state": "open", "body": null }),
        json!({ "number": 4, "title": "Vacuum robots", "state": "open", "pull_request": {} }),
        json!({ "number": 5, "title": "Dark mode for letters", "state": "closed", "state_reason": "completed" }),
    ]);
    // Without a model, the hub compares the words.
    let similar = emil.similar_issues(request.id).await.unwrap();
    assert_eq!(similar.iter().map(|issue| issue.number).collect::<Vec<_>>(), [3]);
    assert_eq!(similar[0].url, "https://github.com/anna/homehub/issues/3");

    // On GitHub they press the button, and change the title there.
    issues.lock().unwrap().push(json!({ "number": 7, "title": "Vacuums!", "state": "open", "body": draft.body }));
    let issue = NewIssue { title: draft.title, body: draft.body };
    let page = emil.issue_page(request.id, &issue).await.unwrap();
    assert!(page.url.starts_with("https://github.com/anna/homehub/issues/new?title=Start+the+robot+vacuum&body="));
    let url = "https://github.com/anna/homehub/issues/7".to_owned();
    let found = until(&emil, |request| matches!(request.on_github, Some(OnGitHub::Issue { .. }))).await;
    assert_eq!((found.on_github, found.state), (Some(OnGitHub::Issue { number: 7, url }), FeatureState::Open));

    // It is built, but later than this hub.
    let close = |at: &str| {
        let mut issues = issues.lock().unwrap();
        let issue = issues.iter_mut().find(|issue| issue["number"] == 7).unwrap();
        issue["state"] = "closed".into();
        issue["state_reason"] = "completed".into();
        issue["closed_at"] = at.into();
    };
    close("2099-01-01T00:00:00Z");
    emil.follow_issue(request.id, Some(7)).await.unwrap();
    until(&emil, |request| request.state == FeatureState::Coming).await;
    let of_it = async || {
        let all = emil.notices().await.unwrap();
        all.into_iter().find(|notice| notice.id.starts_with("features:"))
    };
    assert_eq!(of_it().await, None);
    // With a version that has it, there is a notice.
    close("2020-01-01T00:00:00Z");
    emil.follow_issue(request.id, Some(7)).await.unwrap();
    until(&emil, |request| request.state == FeatureState::Done).await;
    let notice = of_it().await.unwrap();
    assert_eq!(notice.title, "Now available: Start the robot vacuum");
    let Does::Touch(reopen) = &notice.presses[1].does else { panic!("{:?}", notice.presses) };
    let pressed = emil.press_notice(&PressNotice { id: notice.id.clone(), with: Some(reopen.clone()) }).await.unwrap();
    assert_eq!(emil.feature(request.id).await.unwrap().state, FeatureState::Open);
    emil.take_back_press(&TakeBack { id: notice.id, with: pressed.back.unwrap() }).await.unwrap();
    assert_eq!(emil.feature(request.id).await.unwrap().state, FeatureState::Done);
}

#[tokio::test]
async fn without_a_project_it_stays_at_home() {
    let folder = tempfile::tempdir().unwrap();
    let place = folder.path().display().to_string();
    let hub = TestHub::start_with(|config| config.updates_from = Some(place)).await;
    let emil = owner(&hub).await;
    let request = emil.add_feature(&vacuum(Audience::Home)).await.unwrap();
    assert_eq!(emil.features().await.unwrap().repository, None);
    assert!(emil.issue_draft(request.id).await.is_err());
}
