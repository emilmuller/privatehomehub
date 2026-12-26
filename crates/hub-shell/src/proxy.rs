//! The only way from a sandbox to the internet. It knows by name what a program wants to reach, lets it through to where
//! packages and code come from, and to what somebody has allowed besides. Nothing at home can be reached this way.
//!
//! It does not see what goes through, because nearly all of that is encrypted.

use std::{
    collections::HashSet,
    convert::Infallible,
    io,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::Duration,
};

use http_body_util::{Either, Full};
use hub_internet::find_public;
use hyper::{
    HeaderMap, Method, Request, Response, StatusCode, Uri,
    body::{Bytes, Incoming},
    client::conn::http1 as client,
    header::{CONNECTION, HOST, HeaderName},
    server::conn::http1 as server,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use tokio::{
    net::{TcpListener, TcpStream},
    task::AbortHandle,
    time::timeout,
};

use crate::{lock, runner::Tell};

/// Where packages, compilers and code come from. A `*.` stands for everything below a name.
const KNOWN: &[&str] = &[
    // Code
    "github.com",
    "api.github.com",
    "codeload.github.com",
    "*.githubusercontent.com",
    "gitlab.com",
    "bitbucket.org",
    "codeberg.org",
    "git.sr.ht",
    // JavaScript
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "repo.yarnpkg.com",
    "nodejs.org",
    "jsr.io",
    "npm.jsr.io",
    "deno.land",
    "dl.deno.land",
    "esm.sh",
    "unpkg.com",
    "cdn.jsdelivr.net",
    "cdnjs.cloudflare.com",
    "cdn.playwright.dev",
    "playwright.download.prss.microsoft.com",
    "download.cypress.io",
    // Python
    "pypi.org",
    "files.pythonhosted.org",
    "download.pytorch.org",
    "conda.anaconda.org",
    "repo.anaconda.com",
    "releases.astral.sh",
    // Rust
    "crates.io",
    "index.crates.io",
    "static.crates.io",
    "static.rust-lang.org",
    // Go
    "go.dev",
    "golang.org",
    "gopkg.in",
    "proxy.golang.org",
    "sum.golang.org",
    // Java, Kotlin and Android
    "repo.maven.apache.org",
    "repo1.maven.org",
    "maven.google.com",
    "dl.google.com",
    "plugins.gradle.org",
    "plugins-artifacts.gradle.org",
    "services.gradle.org",
    "downloads.gradle.org",
    "jitpack.io",
    "api.adoptium.net",
    // .NET
    "api.nuget.org",
    "www.nuget.org",
    "globalcdn.nuget.org",
    "builds.dotnet.microsoft.com",
    "dotnetcli.azureedge.net",
    // Others
    "rubygems.org",
    "index.rubygems.org",
    "repo.packagist.org",
    "packagist.org",
    "getcomposer.org",
    "pub.dev",
    "hex.pm",
    "repo.hex.pm",
    "builds.hex.pm",
    "hackage.haskell.org",
    "cdn.cocoapods.org",
    "download.swift.org",
    "ziglang.org",
    "huggingface.co",
    "*.hf.co",
    "fonts.googleapis.com",
    "fonts.gstatic.com",
    // Go, Dart and Chrome keep their downloads here.
    "storage.googleapis.com",
];
const PATIENCE: Duration = Duration::from_secs(20);

/// Is there until it is dropped.
pub struct Proxy {
    pub port: u16,
    listens: AbortHandle,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.listens.abort();
    }
}

struct Door {
    allowed: Vec<String>,
    /// Hosts that a program could not reach, each of them once.
    refused: Mutex<HashSet<String>>,
    tell: Tell,
}

type Body = Either<Incoming, Full<Bytes>>;

impl Proxy {
    /// Lets programs also reach what is in `allowed`. Has to be called where Tokio runs.
    pub async fn open(allowed: &[String], tell: Tell) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let allowed = allowed.iter().map(|host| host.trim().to_lowercase()).collect();
        let door = Arc::new(Door { allowed, refused: Mutex::default(), tell });
        let listens = tokio::spawn(async move {
            // The connections end with the door.
            let mut open = tokio::task::JoinSet::new();
            while let Ok((peer, _)) = listener.accept().await {
                let door = door.clone();
                let serve = service_fn(move |request| {
                    let door = door.clone();
                    async move { Ok::<_, Infallible>(door.pass(request).await) }
                });
                open.spawn(async move {
                    let mut server = server::Builder::new();
                    server.preserve_header_case(true).title_case_headers(true);
                    let _ = server.serve_connection(TokioIo::new(peer), serve).with_upgrades().await;
                });
                while open.try_join_next().is_some() {}
            }
        });
        Ok(Self { port, listens: listens.abort_handle() })
    }
}

/// Whether a host is one of these. A `*.` stands for everything below a name.
fn is_among<'a>(host: &str, mut hosts: impl Iterator<Item = &'a str>) -> bool {
    hosts.any(|known| match known.strip_prefix("*.") {
        Some(name) => host.strip_suffix(name).is_some_and(|rest| rest.ends_with('.')),
        None => host == known,
    })
}

impl Door {
    async fn pass(&self, request: Request<Incoming>) -> Response<Body> {
        let is_tunnel = request.method() == Method::CONNECT;
        let Some(host) = request.uri().host().map(|host| host.trim_end_matches('.').to_lowercase()) else {
            return said(StatusCode::BAD_REQUEST, "This is a proxy, which needs a complete address.".into());
        };
        let port = request.uri().port_u16().unwrap_or(if is_tunnel { 443 } else { 80 });
        if !is_among(&host, KNOWN.iter().copied().chain(self.allowed.iter().map(String::as_str))) {
            return said(StatusCode::FORBIDDEN, self.refuse(&host));
        }
        let there = match timeout(PATIENCE, connect(&host, port)).await {
            Ok(Ok(there)) => there,
            Ok(Err(error)) => return said(StatusCode::BAD_GATEWAY, format!("{host} can't be reached: {error}")),
            Err(_) => return said(StatusCode::GATEWAY_TIMEOUT, format!("{host} doesn't answer")),
        };
        if is_tunnel {
            tokio::spawn(tunnel(request, there));
            return Response::new(Either::Right(Full::default()));
        }
        match forward(request, there).await {
            Ok(response) => response.map(Either::Left),
            Err(error) => said(StatusCode::BAD_GATEWAY, format!("{host}: {error}")),
        }
    }

    fn refuse(&self, host: &str) -> String {
        let text = format!("The sandbox blocked a connection to {host}");
        if lock(&self.refused).insert(host.to_owned()) {
            (self.tell)(&format!("[{text}]"));
        }
        format!("{text}.\n")
    }
}

fn said(status: StatusCode, text: String) -> Response<Body> {
    let mut response = Response::new(Either::Right(Full::from(text)));
    *response.status_mut() = status;
    response
}

async fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let there = TcpStream::connect(&*find_public(host, port).await?).await?;
    there.set_nodelay(true)?;
    Ok(there)
}

/// Passes everything on in both directions, for as long as both want.
async fn tunnel(request: Request<Incoming>, mut there: TcpStream) {
    if let Ok(peer) = hyper::upgrade::on(request).await {
        let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(peer), &mut there).await;
    }
}

/// What is not encrypted, such as some old lists of packages.
async fn forward(mut request: Request<Incoming>, there: TcpStream) -> hyper::Result<Response<Incoming>> {
    let (mut sender, connection) = client::handshake(TokioIo::new(there)).await?;
    tokio::spawn(connection);
    let uri = request.uri().clone();
    if let Some(host) = uri.authority().and_then(|host| host.as_str().parse().ok()) {
        request.headers_mut().insert(HOST, host);
    }
    let path = uri.path_and_query().map_or("/", |path| path.as_str());
    *request.uri_mut() = path.parse().unwrap_or(Uri::from_static("/"));
    only_for_the_way(request.headers_mut());
    let mut response = sender.send_request(request).await?;
    only_for_the_way(response.headers_mut());
    Ok(response)
}

/// Takes away what is meant for the next program on the way and not for the last one.
fn only_for_the_way(headers: &mut HeaderMap) {
    let named = headers.get_all(CONNECTION).iter().filter_map(|names| names.to_str().ok());
    let named: Vec<HeaderName> =
        named.flat_map(|names| names.split(',')).filter_map(|name| name.trim().parse().ok()).collect();
    for name in named {
        headers.remove(name);
    }
    for name in ["connection", "proxy-connection", "keep-alive", "proxy-authorization", "te", "upgrade"] {
        headers.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    async fn ask(port: u16, text: &str) -> String {
        let mut peer = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
        peer.write_all(text.as_bytes()).await.unwrap();
        let mut out = vec![0; 400];
        let count = peer.read(&mut out).await.unwrap();
        String::from_utf8_lossy(&out[..count]).into_owned()
    }

    #[tokio::test]
    async fn only_known_hosts_can_be_reached() {
        let told = Arc::new(Mutex::new(Vec::new()));
        let tell = told.clone();
        let tell: Tell = Arc::new(move |line: &str| lock(&tell).push(line.to_owned()));
        let proxy = Proxy::open(&["Example.com".into()], tell).await.unwrap();
        for _ in 0..2 {
            let out =
                ask(proxy.port, "CONNECT evil.example.net:443 HTTP/1.1\r\nHost: evil.example.net:443\r\n\r\n").await;
            assert!(out.starts_with("HTTP/1.1 403"), "{out}");
        }
        assert_eq!(*lock(&told), ["[The sandbox blocked a connection to evil.example.net]"]);
        // What somebody allows still has to be on the internet.
        let proxy = Proxy::open(&["localhost".into()], Arc::new(|_: &str| ())).await.unwrap();
        let out = ask(proxy.port, "GET http://localhost:1/ HTTP/1.1\r\nHost: localhost:1\r\n\r\n").await;
        assert!(out.starts_with("HTTP/1.1 502"), "{out}");
        let out = ask(proxy.port, "GET / HTTP/1.1\r\nHost: github.com\r\n\r\n").await;
        assert!(out.starts_with("HTTP/1.1 400"), "{out}");
    }

    #[test]
    fn a_star_stands_for_everything_below_a_name() {
        let is_known = |host: &str| is_among(host, KNOWN.iter().copied());
        assert!(is_known("raw.githubusercontent.com") && is_known("github.com"));
        assert!(!is_known("githubusercontent.com") && !is_known("evilgithubusercontent.com"));
        assert!(!is_known("github.com.example.com") && !is_known("a.github.com"));
    }
}
