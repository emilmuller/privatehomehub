//! The only way out for the browser.
//!
//! The hub stands inside the home network, and a web page could send the browser to the router or to other devices at
//! home. So the browser does not look up names or open connections by itself. It asks this proxy, which only leads to
//! the public internet.

use std::{io, net::SocketAddr};

use hub_internet::find_public;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use url::Url;

const LONGEST_HEAD: usize = 64 * 1024;

pub struct Gate {
    pub address: SocketAddr,
    task: JoinHandle<()>,
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Gate {
    /// `only_public` is only ever false in tests, which run their web server on the same computer.
    pub async fn open(only_public: bool) -> io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let task = tokio::spawn(async move {
            loop {
                if let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        if let Err(error) = lead(stream, only_public).await {
                            tracing::debug!("The browser could not open something: {error}");
                        }
                    });
                }
            }
        });
        Ok(Self { address, task })
    }
}

/// Connects one request with where it wants to go.
async fn lead(mut browser: TcpStream, only_public: bool) -> io::Result<()> {
    let mut head = Vec::new();
    let end = loop {
        if browser.read_buf(&mut head).await? == 0 {
            return Ok(());
        }
        if let Some(end) = head.windows(4).position(|four| four == b"\r\n\r\n") {
            break end + 4;
        }
        if head.len() > LONGEST_HEAD {
            return refuse(browser, "431 Request Header Fields Too Large").await;
        }
    };
    let rest = head.split_off(end);
    let text = String::from_utf8_lossy(&head).into_owned();
    let (first, headers) = text.split_once("\r\n").unwrap_or((&text, ""));
    let mut words = first.split(' ');
    let (Some(method), Some(target)) = (words.next(), words.next()) else {
        return refuse(browser, "400 Bad Request").await;
    };

    if method == "CONNECT" {
        let Ok(url) = Url::parse(&format!("https://{target}")) else {
            return refuse(browser, "400 Bad Request").await;
        };
        let Some(mut site) = connect(&url, only_public).await else {
            return refuse(browser, "502 Bad Gateway").await;
        };
        browser.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?;
        site.write_all(&rest).await?;
        copy_bidirectional(&mut browser, &mut site).await?;
        return Ok(());
    }

    // Without encryption the whole address stands in the first line, and the website expects only its path.
    let Some(url) = Url::parse(target).ok().filter(|url| url.scheme() == "http") else {
        return refuse(browser, "400 Bad Request").await;
    };
    let Some(mut site) = connect(&url, only_public).await else {
        return refuse(browser, "502 Bad Gateway").await;
    };
    let query = url.query().map(|query| format!("?{query}")).unwrap_or_default();
    // One request for each connection, because the next one may be for somewhere else.
    let kept = headers.split("\r\n").filter(|line| {
        let name = line.split(':').next().unwrap_or_default().to_ascii_lowercase();
        !line.is_empty() && !matches!(name.as_str(), "proxy-connection" | "connection" | "proxy-authorization")
    });
    let kept: String = kept.map(|line| format!("{line}\r\n")).collect();
    let request = format!("{method} {}{query} HTTP/1.1\r\n{kept}Connection: close\r\n\r\n", url.path());
    site.write_all(request.as_bytes()).await?;
    site.write_all(&rest).await?;
    copy_bidirectional(&mut browser, &mut site).await?;
    Ok(())
}

async fn connect(url: &Url, only_public: bool) -> Option<TcpStream> {
    let host = url.host_str()?.trim_matches(['[', ']']);
    let port = url.port_or_known_default()?;
    let found: Vec<SocketAddr> = if only_public {
        find_public(host, port).await.ok()?
    } else {
        tokio::net::lookup_host((host, port)).await.ok()?.collect()
    };
    // The address that was checked is the one that is used, so a name cannot lead somewhere else a moment later.
    TcpStream::connect(found.as_slice()).await.ok()
}

async fn refuse(mut browser: TcpStream, why: &str) -> io::Result<()> {
    browser.write_all(format!("HTTP/1.1 {why}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await
}
