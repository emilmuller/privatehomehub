//! Keeps requests to addresses that somebody else came up with on the public internet.
//!
//! The hub stands inside the home network. Without the checks here, it could be tricked into opening the pages of the
//! router or of other devices at home. [`Internet`] takes care of all of it. A caller with a client of its own uses both
//! [`only_public_internet`] for names, and [`check_public`] before every request, also after a redirect.

mod page;

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use bytes::Bytes;
pub use reqwest::{self, Method};
use reqwest::{
    Client, ClientBuilder, Response, StatusCode, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    header::{AUTHORIZATION, HeaderMap, HeaderValue, LOCATION},
};

pub use page::WebPage;

/// Opens addresses that people or the AI came up with.
#[derive(Clone)]
pub struct Internet {
    client: Client,
    only_public: bool,
    for_a_child: bool,
}

/// What a child, and its assistant, read instead of the page.
pub const ONLY_FOR_ADULTS: &str = "This website is on a list of websites for adults, so it isn't opened for a child";

/// Why something could not be opened, in words for people. It never contains the address, which can be a secret.
#[derive(Debug)]
pub enum Problem {
    NoAddress,
    NotTheWeb,
    NotPublic(NotPublic),
    Unreachable(String),
    Circles,
    TooLarge,
    /// A password would travel unencrypted.
    NotPrivate,
    ElsewhereWithKey,
    /// It is for a child, and the website isn't.
    ForAdults,
    /// There is something, but nothing to read. This is what kind it is.
    NoText(String),
    /// The site does not show the page, or has none there. This is what it says instead.
    Refused {
        status: StatusCode,
        says: String,
    },
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAddress => f.write_str("This isn't a web address"),
            Self::NotTheWeb => f.write_str("Only web pages can be opened"),
            Self::NotPublic(problem) => problem.fmt(f),
            Self::Unreachable(cause) => write!(f, "The page can't be reached: {cause}"),
            Self::Circles => f.write_str("The page redirects too many times"),
            Self::NotPrivate => {
                f.write_str("The address has to start with https://, so that nobody can read the password")
            }
            Self::ElsewhereWithKey => {
                f.write_str("This address redirects to another service. Enter the address of that service instead")
            }
            Self::ForAdults => f.write_str(ONLY_FOR_ADULTS),
            Self::TooLarge => f.write_str("The file at this address is too large"),
            Self::NoText(kind) => write!(f, "This isn't a page with text, but {kind}"),
            Self::Refused { status, says } => {
                let end = says.floor_char_boundary(2000);
                write!(f, "{status}\n{}", says[..end].trim_end())
            }
        }
    }
}

impl std::error::Error for Problem {}

impl From<reqwest::Error> for Problem {
    fn from(error: reqwest::Error) -> Self {
        let cause = std::iter::successors(std::error::Error::source(&error), |error| error.source()).last();
        Self::Unreachable(cause.map_or("no response".into(), ToString::to_string))
    }
}

impl Internet {
    /// `only_public` is only ever false in tests, which run their web server on the same computer.
    pub fn new(only_public: bool) -> reqwest::Result<Self> {
        let client = Client::builder()
            .user_agent("Mozilla/5.0 (compatible; HomeHub)")
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            // Every step is checked like the first one, see below.
            .redirect(reqwest::redirect::Policy::none())
            .referer(false);
        let client = if only_public { only_public_internet(client) } else { client };
        Ok(Self { client: client.build()?, only_public, for_a_child: false })
    }

    /// The same without websites that are only for adults, also where another page leads there.
    pub fn for_a_child(&self) -> Self {
        Self { for_a_child: true, ..self.clone() }
    }

    /// Follows redirects. An answer that is not a success is still an answer.
    pub async fn get(&self, address: &str, headers: HeaderMap) -> Result<Response, Problem> {
        self.send(Request { method: Method::GET, address, headers, body: Bytes::new(), key: None }).await
    }

    /// Follows redirects without turning the request into another one.
    pub async fn send(&self, request: Request<'_>) -> Result<Response, Problem> {
        let first = Url::parse(request.address).map_err(|_| Problem::NoAddress)?;
        let mut url = first.clone();
        for _ in 0..10 {
            if !matches!(url.scheme(), "http" | "https") {
                return Err(Problem::NotTheWeb);
            }
            if self.for_a_child && hub_adult_sites::is_adult(url.as_str()) {
                return Err(Problem::ForAdults);
            }
            if self.only_public {
                check_public(&url).map_err(Problem::NotPublic)?;
            }
            let mut sent = self.client.request(request.method.clone(), url.clone()).headers(request.headers.clone());
            if let Some(key) = request.key {
                // Tests have no certificates.
                if self.only_public && url.scheme() != "https" {
                    return Err(Problem::NotPrivate);
                }
                if !are_together(&first, &url) {
                    return Err(Problem::ElsewhereWithKey);
                }
                sent = sent.header(AUTHORIZATION, key);
            }
            if !request.body.is_empty() {
                sent = sent.body(request.body.clone());
            }
            let response = sent.send().await?;
            let next = response.headers().get(LOCATION).and_then(|to| to.to_str().ok());
            match next.filter(|_| response.status().is_redirection()) {
                Some(next) => url = url.join(next).map_err(|_| Problem::NoAddress)?,
                None => return Ok(response),
            }
        }
        Err(Problem::Circles)
    }
}

/// Something to ask for, or to leave there.
pub struct Request<'a> {
    pub method: Method,
    pub address: &'a str,
    pub headers: HeaderMap,
    pub body: Bytes,
    /// What proves who somebody is, for the `Authorization` header. It stays with the service it is for, whatever
    /// redirects say, and never travels unencrypted.
    pub key: Option<&'a HeaderValue>,
}

/// Whether two addresses belong to the same service, such as `caldav.example.com` and `p42-caldav.example.com`.
pub fn are_together(one: &Url, other: &Url) -> bool {
    let (Some(one), Some(other)) = (one.host_str(), other.host_str()) else { return false };
    one == other || hub_sites::owned(one).is_some_and(|name| hub_sites::owned(other) == Some(name))
}

/// Whose site an address leads to, such as `example.com` for `https://news.example.com/today`.
pub fn owner_of(address: &str) -> Option<String> {
    let url = Url::parse(address).ok()?;
    let host = url.host_str()?;
    Some(hub_sites::owned(host).unwrap_or(host).to_owned())
}

/// Everything in an answer, unless that is more than `most` bytes.
pub async fn read(mut response: Response, most: usize) -> Result<Vec<u8>, Problem> {
    let mut body = Vec::new();
    while let Some(piece) = response.chunk().await? {
        if body.len() + piece.len() > most {
            return Err(Problem::TooLarge);
        }
        body.extend_from_slice(&piece);
    }
    Ok(body)
}

/// Names that lead to a device at home are not found.
pub fn only_public_internet(client: ClientBuilder) -> ClientBuilder {
    // A proxy would look up names itself, and its answers could not be checked.
    client.dns_resolver(Arc::new(PublicOnly)).no_proxy()
}

/// Addresses that are numbers are never looked up, so the resolver does not see them.
pub fn check_public(url: &Url) -> Result<(), NotPublic> {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    match host.parse::<IpAddr>() {
        Ok(ip) if !is_public(ip) => Err(NotPublic),
        _ => Ok(()),
    }
}

#[derive(Debug)]
pub struct NotPublic;

impl fmt::Display for NotPublic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Only pages on the public internet can be opened, not devices at home")
    }
}

impl std::error::Error for NotPublic {}

/// Looks up where a name leads, and leaves out everything at home. For whoever opens connections without `reqwest`.
pub async fn find_public(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    let found = tokio::net::lookup_host((host, port)).await?;
    let public: Vec<_> = found.filter(|address| is_public(address.ip())).collect();
    if public.is_empty() { Err(std::io::Error::other(NotPublic)) } else { Ok(public) }
}

struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let public = find_public(name.as_str(), 0).await?;
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b)) // Shared by providers, and by Tailscale.
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b)))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let [a, b, c, ..] = ip.segments();
    // Everything public starts with 2 or 3. Some of it only wraps an IPv4 address, which could be one at home.
    let wrapped = match (a, b) {
        (0x2002, _) => Some(Ipv4Addr::from((u32::from(b) << 16) | u32::from(c))),
        (0x2001, 0) => return false,
        _ => None,
    };
    (0x2000..0x4000).contains(&a) && !(a == 0x2001 && b == 0xdb8) && wrapped.is_none_or(is_public_v4)
}

/// Whether this address belongs to a computer at home. Names that only a home network knows count, and so do the
/// addresses that Tailscale gives to somebody's own devices.
pub fn is_at_home(address: &str) -> bool {
    let Ok(url) = Url::parse(address) else { return false };
    let is_own = |ip: IpAddr| match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    };
    let Some(host) = url.host_str() else { return false };
    let host = host.trim_matches(['[', ']']).trim_end_matches('.').to_lowercase();
    match host.parse() {
        Ok(ip) => is_own(ip),
        Err(_) => {
            !host.contains('.')
                || [".local", ".lan", ".home", ".home.arpa", ".internal"].iter().any(|end| host.ends_with(end))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{are_together, is_at_home, is_public};

    #[test]
    fn passwords_stay_with_the_service_they_are_for() {
        let together = |one: &str, other: &str| {
            are_together(&format!("https://{one}/").parse().unwrap(), &format!("https://{other}/").parse().unwrap())
        };
        assert!(together("caldav.icloud.com", "p42-caldav.icloud.com") && together("a.example", "a.example"));
        assert!(together("10.0.0.1", "10.0.0.1") && !together("10.0.0.1", "11.0.0.1"));
        assert!(!together("one.co.uk", "two.co.uk") && !together("cal.example.com", "example.org"));
    }

    #[test]
    fn addresses_at_home_are_not_public() {
        assert!(is_public("93.184.216.34".parse().unwrap()) && is_public("2606:4700::1111".parse().unwrap()));
        assert!(!is_public("fd7a:115c::1".parse().unwrap()) && !is_public("2002:c0a8:0101::1".parse().unwrap()));
    }

    #[test]
    fn addresses_at_home() {
        for address in [
            "http://localhost:11434/v1",
            "http://192.168.1.20:8080",
            "http://[::1]:1234/v1",
            "http://basement:11434/v1",
            "http://basement.local/v1",
            "http://100.101.2.3:11434/v1",
        ] {
            assert!(is_at_home(address), "{address}");
        }
        for address in ["https://api.example.com/v1", "http://8.8.8.8/v1", "http://100.200.1.1", "nonsense"] {
            assert!(!is_at_home(address), "{address}");
        }
    }
}
