//! Keeps requests to addresses that somebody else came up with on the public internet.
//!
//! The hub stands inside the home network. Without the checks here, it could be tricked into opening the pages of the
//! router or of other devices at home. [`Internet`] takes care of all of it. A caller with a client of its own uses both
//! [`only_public_internet`] for names, and [`check_public`] before every request, also after a redirect.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use reqwest::{
    Client, ClientBuilder, Response, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    header::{HeaderMap, LOCATION},
};

/// Opens addresses that people or the AI came up with.
#[derive(Clone)]
pub struct Internet {
    client: Client,
    only_public: bool,
}

/// Why something could not be opened, in words for people. It never contains the address, which can be a secret.
#[derive(Debug)]
pub enum Problem {
    NoAddress,
    NotTheWeb,
    NotPublic(NotPublic),
    Unreachable(String),
    Circles,
    TooLarge,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAddress => f.write_str("This is not a web address"),
            Self::NotTheWeb => f.write_str("Only web pages can be opened"),
            Self::NotPublic(problem) => problem.fmt(f),
            Self::Unreachable(cause) => write!(f, "The page cannot be reached: {cause}"),
            Self::Circles => f.write_str("The page sends its visitors around in circles"),
            Self::TooLarge => f.write_str("There is more at this address than the hub can take"),
        }
    }
}

impl std::error::Error for Problem {}

impl From<reqwest::Error> for Problem {
    fn from(error: reqwest::Error) -> Self {
        let cause = std::iter::successors(std::error::Error::source(&error), |error| error.source()).last();
        Self::Unreachable(cause.map_or("no answer".into(), ToString::to_string))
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
        Ok(Self { client: client.build()?, only_public })
    }

    /// Follows redirects. An answer that is not a success is still an answer.
    pub async fn get(&self, address: &str, headers: HeaderMap) -> Result<Response, Problem> {
        let mut url = Url::parse(address).map_err(|_| Problem::NoAddress)?;
        for _ in 0..10 {
            if !matches!(url.scheme(), "http" | "https") {
                return Err(Problem::NotTheWeb);
            }
            if self.only_public {
                check_public(&url).map_err(Problem::NotPublic)?;
            }
            let response = self.client.get(url.clone()).headers(headers.clone()).send().await?;
            let next = response.headers().get(LOCATION).and_then(|to| to.to_str().ok());
            match next.filter(|_| response.status().is_redirection()) {
                Some(next) => url = url.join(next).map_err(|_| Problem::NoAddress)?,
                None => return Ok(response),
            }
        }
        Err(Problem::Circles)
    }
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

#[cfg(test)]
mod tests {
    use super::is_public;

    #[test]
    fn addresses_at_home_are_not_public() {
        assert!(is_public("93.184.216.34".parse().unwrap()) && is_public("2606:4700::1111".parse().unwrap()));
        assert!(!is_public("fd7a:115c::1".parse().unwrap()) && !is_public("2002:c0a8:0101::1".parse().unwrap()));
    }
}
