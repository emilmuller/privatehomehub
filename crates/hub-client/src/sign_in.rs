//! Signing in on a page of another service. The page opens in the browser of this device, and sends its answer to an
//! address that only this device can reach.

use std::{net::Ipv4Addr, time::Duration};

use hub_protocol::accounts::{BeginSignIn, FinishSignIn, SignInPage};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

use crate::{Error, Session};

/// How long a page may stay open.
const PATIENCE: Duration = Duration::from_secs(20 * 60);

const DONE: &str = include_str!("signed_in.html");

/// What the hub will do with an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInFor {
    Calendars,
    Mail,
    /// The AI of this person answers with a subscription that they have there.
    Models,
}

/// Somebody is about to sign in somewhere else.
pub struct PageSignIn {
    listener: TcpListener,
    page: SignInPage,
}

impl PageSignIn {
    /// Asks the hub for the page of a service. `username` is who they are there, if they said so.
    pub async fn begin(
        session: &Session,
        what: SignInFor,
        service: &str,
        username: Option<String>,
    ) -> Result<Self, Error> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let wanted = BeginSignIn { service: service.into(), port: listener.local_addr()?.port(), username };
        let path = match what {
            SignInFor::Calendars => "/calendar/accounts/begin",
            SignInFor::Mail => "/mail/accounts/begin",
            SignInFor::Models => "/ai/own/sign-in/begin",
        };
        let page = session.post(path, &wanted).await?;
        Ok(Self { listener, page })
    }

    /// The page to open in a browser.
    pub fn address(&self) -> &str {
        &self.page.address
    }

    /// Waits until they are done there. `None` if that takes too long.
    pub async fn answer(self) -> Option<FinishSignIn> {
        let answer = async {
            loop {
                let Ok((stream, _)) = self.listener.accept().await else { continue };
                let read = tokio::time::timeout(Duration::from_secs(5), hear(stream, &self.page.state)).await;
                // Browsers also ask for an icon, or connect and say nothing.
                if let Ok(Some(answer)) = read {
                    return FinishSignIn { id: self.page.id, answer };
                }
            }
        };
        tokio::time::timeout(PATIENCE, answer).await.ok()
    }
}

/// Reads what a browser asks for, and says goodbye if it is the answer.
async fn hear(mut stream: TcpStream, state: &str) -> Option<String> {
    let mut heard = vec![];
    while !heard.ends_with(b"\r\n\r\n") && heard.len() < 64 * 1024 {
        if stream.read_buf(&mut heard).await.ok()? == 0 {
            break;
        }
    }
    let heard = String::from_utf8_lossy(&heard);
    let (_, answer) = heard.strip_prefix("GET ")?.split(' ').next()?.split_once('?')?;
    let (status, page) = if answer.contains(state) { ("200 OK", DONE) } else { ("404 Not Found", "") };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Referrer-Policy: no-referrer\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        page.len()
    );
    stream.write_all(format!("{head}{page}").as_bytes()).await.ok()?;
    stream.shutdown().await.ok();
    (!page.is_empty()).then(|| answer.to_owned())
}
