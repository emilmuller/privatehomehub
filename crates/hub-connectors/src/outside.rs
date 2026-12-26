//! Opens the addresses of servers, and of the services where people sign in to them.
//!
//! All of these are typed or pasted by people, or named by a server. So everything goes to the public internet and
//! encrypted, except for a server on another device at home that an administrator has added.

use std::time::Duration;

use hub_internet::{
    check_public, only_public_internet,
    reqwest::{self, Client, redirect::Policy},
};
use rmcp::transport::auth::{OAuthHttpClient, OAuthHttpClientFuture, OAuthHttpRedirectPolicy, OAuthHttpRequest};
use url::Url;

/// What a service may answer when somebody signs in there.
const MOST_ANSWER: usize = 1024 * 1024;
const MOST_REDIRECTS: usize = 5;

#[derive(Clone)]
pub struct Outside {
    public: Client,
    at_home: Client,
    /// Only ever false in tests, which run the servers on the same computer.
    only_public: bool,
}

/// How far requests for one server may go.
#[derive(Clone)]
pub struct Reach {
    pub client: Client,
    is_public: bool,
}

impl Outside {
    pub fn new(only_public: bool) -> reqwest::Result<Self> {
        let client = || {
            Client::builder()
                .user_agent(concat!("PrivateHomeHub/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(15))
                // A server may move something to another path, but a key never goes to another one.
                .redirect(Policy::custom(|attempt| {
                    let first = attempt.previous().first().map(Url::origin);
                    if attempt.previous().len() <= MOST_REDIRECTS && first == Some(attempt.url().origin()) {
                        attempt.follow()
                    } else {
                        attempt.stop()
                    }
                }))
                .referer(false)
        };
        Ok(Self { public: only_public_internet(client()).build()?, at_home: client().build()?, only_public })
    }

    pub fn only_public(&self) -> bool {
        self.only_public
    }

    pub fn reach(&self, is_at_home: bool) -> Reach {
        let is_public = self.only_public && !is_at_home;
        Reach { client: if is_public { self.public.clone() } else { self.at_home.clone() }, is_public }
    }
}

impl Reach {
    /// Why a request may not go to an address, in words for people.
    pub fn check(&self, address: &str) -> Result<Url, String> {
        let url = Url::parse(address).map_err(|_| "This isn't a web address".to_owned())?;
        match url.scheme() {
            "https" => {}
            "http" if !self.is_public => {}
            "http" => return Err("The address has to start with https://, so that nobody can read along".into()),
            _ => return Err("This isn't a web address".into()),
        }
        if self.is_public {
            check_public(&url).map_err(|_| "Only administrators can add servers at home".to_owned())?;
        }
        Ok(url)
    }
}

/// Signing in goes the same way as everything else.
impl OAuthHttpClient for Reach {
    fn execute(&self, asked: OAuthHttpRequest) -> OAuthHttpClientFuture<'_> {
        Box::pin(async move {
            let (head, body) = asked.request.into_parts();
            let mut url = self.check(&head.uri.to_string())?;
            // Redirects are followed here, because each step has to be checked like the first one.
            let client = &self.client;
            for _ in 0..=MOST_REDIRECTS {
                let request = client.request(head.method.clone(), url.clone()).headers(head.headers.clone());
                let request = request.timeout(asked.timeout.unwrap_or(Duration::from_secs(30))).body(body.clone());
                let mut answer = request.send().await?;
                let next = answer.headers().get(reqwest::header::LOCATION).and_then(|to| to.to_str().ok());
                if let Some(next) = next.filter(|_| {
                    answer.status().is_redirection() && asked.redirect_policy == OAuthHttpRedirectPolicy::Follow
                }) {
                    url = self.check(url.join(next)?.as_str())?;
                    continue;
                }
                let mut whole = http::Response::builder().status(answer.status());
                if let Some(headers) = whole.headers_mut() {
                    headers.extend(answer.headers().clone());
                }
                let mut body = Vec::new();
                while let Some(piece) = answer.chunk().await? {
                    if body.len() + piece.len() > MOST_ANSWER {
                        return Err("The answer is too long".into());
                    }
                    body.extend_from_slice(&piece);
                }
                return Ok(whole.body(body)?);
            }
            Err("The address redirects too many times".into())
        })
    }
}
