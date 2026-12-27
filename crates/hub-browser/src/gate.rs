//! The only way out for the browser.
//!
//! The hub stands inside the home network, and a web page could send the browser to the router or to other devices at
//! home. So the browser does not look up names or open connections by itself. It asks this proxy, which knows how far
//! the pages of one conversation may reach.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
};

use hub_internet::{ONLY_FOR_ADULTS, find_public};
use parking_lot::Mutex;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use url::Url;

const LONGEST_HEAD: usize = 64 * 1024;

/// How far pages may reach. Other devices at home are never part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    pub this_computer: ThisComputer,
    pub internet: Internet,
}

/// Which programs on this very computer pages may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThisComputer {
    Nothing,
    /// Only what listens on this port, such as made-up websites. For the AI they are like any other website.
    Port(u16),
    /// All of them, for somebody who is making a website on it.
    Everything,
}

impl ThisComputer {
    fn allows(self, port: u16) -> bool {
        match self {
            Self::Nothing => false,
            Self::Port(only) => port == only,
            Self::Everything => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Internet {
    Everywhere,
    /// Everything but websites that are only for adults.
    ForAChild,
    /// Only these hosts.
    Only(Vec<String>),
}

impl Reach {
    /// Everything on the public internet, and nothing at home.
    pub const PUBLIC: Self = Self { this_computer: ThisComputer::Nothing, internet: Internet::Everywhere };

    fn allows(&self, host: &str) -> bool {
        match &self.internet {
            Internet::Everywhere => true,
            Internet::ForAChild => !hub_adult_sites::is_adult(host),
            Internet::Only(hosts) => hosts.iter().any(|known| known.eq_ignore_ascii_case(host)),
        }
    }
}

/// Whether this leads to the computer it is asked on. Browsers send every name under `localhost` there.
pub fn is_this_computer(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost") || host.parse().is_ok_and(|ip: IpAddr| ip.is_loopback())
}

struct Rules {
    reach: Reach,
    /// Hosts that a page asked for and did not get, since somebody last looked.
    refused: Vec<String>,
}

pub struct Gate {
    pub address: SocketAddr,
    rules: Arc<Mutex<Rules>>,
    task: JoinHandle<()>,
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Gate {
    pub async fn open(reach: Reach) -> io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let rules = Arc::new(Mutex::new(Rules { reach, refused: Vec::new() }));
        let mine = rules.clone();
        let task = tokio::spawn(async move {
            loop {
                if let Ok((stream, _)) = listener.accept().await {
                    let rules = mine.clone();
                    tokio::spawn(async move {
                        if let Err(error) = lead(stream, &rules).await {
                            tracing::debug!("The browser could not open something: {error}");
                        }
                    });
                }
            }
        });
        Ok(Self { address, rules, task })
    }

    pub fn reach(&self) -> Reach {
        self.rules.lock().reach.clone()
    }

    pub fn set_reach(&self, reach: Reach) {
        self.rules.lock().reach = reach;
    }

    pub fn take_refused(&self) -> Vec<String> {
        std::mem::take(&mut self.rules.lock().refused)
    }
}

/// Connects one request with where it wants to go.
async fn lead(mut browser: TcpStream, rules: &Mutex<Rules>) -> io::Result<()> {
    let mut head = Vec::new();
    let end = loop {
        if browser.read_buf(&mut head).await? == 0 {
            return Ok(());
        }
        if let Some(end) = head.windows(4).position(|four| four == b"\r\n\r\n") {
            break end + 4;
        }
        if head.len() > LONGEST_HEAD {
            return refuse(browser, "431 Request Header Fields Too Large", "").await;
        }
    };
    let rest = head.split_off(end);
    let text = String::from_utf8_lossy(&head).into_owned();
    let (first, headers) = text.split_once("\r\n").unwrap_or((&text, ""));
    let mut words = first.split(' ');
    let (Some(method), Some(target)) = (words.next(), words.next()) else {
        return refuse(browser, "400 Bad Request", "").await;
    };

    if method == "CONNECT" {
        let Ok(url) = Url::parse(&format!("https://{target}")) else {
            return refuse(browser, "400 Bad Request", "").await;
        };
        let mut site = match connect(&url, rules).await {
            Ok(site) => site,
            Err(why) => return refuse(browser, "502 Bad Gateway", &why).await,
        };
        browser.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?;
        site.write_all(&rest).await?;
        copy_bidirectional(&mut browser, &mut site).await?;
        return Ok(());
    }

    // Without encryption the whole address stands in the first line, and the website expects only its path.
    let Some(url) = Url::parse(target).ok().filter(|url| url.scheme() == "http") else {
        return refuse(browser, "400 Bad Request", "").await;
    };
    let mut site = match connect(&url, rules).await {
        Ok(site) => site,
        Err(why) => return refuse(browser, "502 Bad Gateway", &why).await,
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

/// Says in words what is wrong when it does not work.
async fn connect(url: &Url, rules: &Mutex<Rules>) -> Result<TcpStream, String> {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    let port = url.port_or_known_default().unwrap_or(80);
    let reach = rules.lock().reach.clone();
    if reach.this_computer.allows(port) && is_this_computer(host) {
        // Some programs only listen on one of the two.
        let both =
            [SocketAddr::from((Ipv4Addr::LOCALHOST, port)), SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port))];
        let nobody =
            |_| format!("Connection refused by {host}:{port}. The program isn't running, or hasn't started yet.");
        return TcpStream::connect(both.as_slice()).await.map_err(nobody);
    }
    if !reach.allows(host) {
        let mut rules = rules.lock();
        if !rules.refused.iter().any(|known| known == host) {
            rules.refused.push(host.into());
        }
        if reach.internet == Internet::ForAChild {
            return Err(format!("{ONLY_FOR_ADULTS}."));
        }
        return Err(format!("Access to {host} isn't allowed on this page."));
    }
    let found = find_public(host, port).await.map_err(|_| format!("{host} can't be found on the internet."))?;
    // The address that was checked is the one that is used, so a name cannot lead somewhere else a moment later.
    TcpStream::connect(found.as_slice()).await.map_err(|_| format!("{host} isn't responding."))
}

async fn refuse(mut browser: TcpStream, status: &str, why: &str) -> io::Result<()> {
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n");
    browser.write_all(format!("{head}Content-Length: {}\r\n\r\n{why}", why.len()).as_bytes()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_child_gets_to_no_website_for_adults() {
        let url = "https://www.pornhub.com/".parse().unwrap();
        let reach = Reach { internet: Internet::ForAChild, ..Reach::PUBLIC };
        assert!(reach.allows("en.wikipedia.org"));
        let refused = connect(&url, &Mutex::new(Rules { reach, refused: Vec::new() })).await.unwrap_err();
        assert!(refused.starts_with(ONLY_FOR_ADULTS), "{refused}");
    }

    #[tokio::test]
    async fn one_port_of_this_computer_is_not_all_of_it() {
        let made_up = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let private = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = made_up.local_addr().unwrap().port();
        let reaches = async |this_computer, host: &str, of: &TcpListener| {
            let url = format!("http://{host}:{}/", of.local_addr().unwrap().port()).parse().unwrap();
            let reach = Reach { this_computer, internet: Internet::Only(Vec::new()) };
            connect(&url, &Mutex::new(Rules { reach, refused: Vec::new() })).await.is_ok()
        };
        for host in ["clinic.localhost", "localhost", "127.0.0.1"] {
            assert!(reaches(ThisComputer::Port(port), host, &made_up).await, "{host}");
            assert!(!reaches(ThisComputer::Port(port), host, &private).await, "{host}");
            assert!(reaches(ThisComputer::Everything, host, &private).await, "{host}");
            assert!(!reaches(ThisComputer::Nothing, host, &made_up).await, "{host}");
        }
    }
}
