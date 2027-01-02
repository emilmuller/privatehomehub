//! Where a TV gets what it shows. It can't sign in, and it knows no certificate of a home. So this is a door of its own,
//! without encryption, that is only there while something is playing. It has no fixed port, it only opens for devices at
//! home, and behind it is nothing but what is playing right now, at an address that nobody can guess.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
};

use axum::{
    Router,
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use hub_files::{Files, Viewer};
use parking_lot::Mutex;
use tokio::{net::TcpListener, task::AbortHandle};
use uuid::Uuid;

/// A TV still asks for the one before while it loads the next one.
const KEPT: usize = 3;

pub(crate) struct Door {
    pub port: u16,
    behind: Arc<Behind>,
    serves: AbortHandle,
}

struct Behind {
    files: Files,
    open: Mutex<Vec<Open>>,
}

struct Open {
    key: String,
    viewer: Viewer,
    file: Uuid,
}

impl Drop for Door {
    fn drop(&mut self) {
        self.serves.abort();
    }
}

impl Door {
    pub async fn open(files: Files) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        let port = listener.local_addr()?.port();
        let behind = Arc::new(Behind { files, open: Mutex::default() });
        // Most TVs look at the name as well to find out what it is.
        let routes = Router::new().route("/{key}/{name}", get(content)).with_state(behind.clone());
        let serves = axum::serve(listener, routes.into_make_service_with_connect_info::<SocketAddr>());
        let serves = tokio::spawn(async move {
            if let Err(error) = serves.await {
                tracing::error!(%error, "TVs can't get anything from the hub any more");
            }
        });
        Ok(Self { port, behind, serves: serves.abort_handle() })
    }

    /// Where a TV finds the file now, without the address of this computer.
    pub fn show(&self, viewer: Viewer, file: Uuid, name: &str) -> String {
        let key = Uuid::new_v4().simple().to_string();
        let path = format!("/{key}/{name}");
        let mut open = self.behind.open.lock();
        open.push(Open { key, viewer, file });
        let old = open.len().saturating_sub(KEPT);
        open.drain(..old);
        path
    }
}

async fn content(
    State(behind): State<Arc<Behind>>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    Path((key, _)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let found = behind.open.lock().iter().find(|one| one.key == key).map(|one| (one.viewer.clone(), one.file));
    let Some((viewer, file)) = found.filter(|_| hub_entrance::is_at_home(from.ip())) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut answer = match behind.files.for_tv(&viewer, file, &headers).await {
        Ok(answer) => answer,
        Err(error) => {
            tracing::warn!(?error, "A TV didn't get what it should show");
            return StatusCode::NOT_FOUND.into_response();
        }
    };
    // TVs only let people wind a video if somebody tells them in their own words that this works.
    let facts = "DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000";
    for (name, value) in [("contentfeatures.dlna.org", facts), ("transfermode.dlna.org", "Streaming")] {
        answer.headers_mut().insert(HeaderName::from_static(name), HeaderValue::from_static(value));
    }
    answer
}
