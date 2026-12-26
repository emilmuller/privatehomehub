//! Finds the logo of a company where the company itself publishes it: in its domain, for programs that show mail (BIMI),
//! and on its own website, for browsers and phones that keep a link to it.
//!
//! Nobody else is asked, because a service that knows all logos would learn who writes to the people at home. The company
//! only learns that some hub looked at its website.
//!
//! Anybody can put any picture on a website of their own, also the logo of somebody else. So a logo says nothing about who
//! somebody is, and whoever shows one makes sure first that the company is no stranger. See [`Print`] for a picture that
//! several sites have.

mod draw;
mod page;
mod whose;

use std::{sync::Arc, time::Duration};

use hub_internet::{
    Internet, Problem, are_together,
    reqwest::{
        Url,
        header::{ACCEPT, HeaderMap, HeaderValue},
    },
};
use n0_dns_resolver::DnsResolver;

use draw::Drawn;
pub use draw::Print;
use page::Link;
pub use whose::is_company;

/// The largest page and the largest picture that are worth waiting for, in bytes.
const MOST_PAGE: usize = 4 << 20;
const MOST_PICTURE: usize = 4 << 20;
const PATIENCE: Duration = Duration::from_secs(20);
/// How many pictures of one website to try.
const TRIES: usize = 6;

/// The logo of a company, ready to be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logo {
    /// A square PNG without anything see-through in it.
    pub picture: Vec<u8>,
    /// To compare it with others.
    pub print: Print,
}

/// Looks for logos. Cheap to clone.
#[derive(Clone)]
pub struct Logos {
    internet: Internet,
    /// `None` if all websites are only made up.
    dns: Option<Arc<DnsResolver>>,
    /// Where made-up websites are, each in a folder with the name of its site.
    pretend: Option<Arc<str>>,
}

impl Logos {
    pub fn new(internet: Internet) -> Self {
        // Only what this computer asks anyway. Whoever runs another one would learn whose logos the hub looks for.
        let dns = DnsResolver::builder().use_system_config().build();
        Self { internet, dns: Some(Arc::new(dns)), pretend: None }
    }

    /// Only to try things out: finds the website of `shop.example` at `{address}/shop.example/`.
    pub fn pretend(internet: Internet, address: &str) -> Self {
        Self { internet, dns: None, pretend: Some(address.trim_end_matches('/').into()) }
    }

    /// Whether there can be a website at all. Nobody can own a name such as `printer.local`.
    pub fn may_have(&self, site: &str) -> bool {
        self.pretend.is_some() || psl::suffix(site.as_bytes()).is_some_and(|suffix| suffix.is_known())
    }

    /// The logo of whoever owns a site, such as `example.com`. Nothing means that it has none that anybody would recognize,
    /// and a problem that it may be there another time.
    pub async fn find(&self, site: &str) -> Result<Option<Logo>, Problem> {
        if !self.may_have(site) {
            return Ok(None);
        }
        if let Some(address) = self.for_mail(site).await
            && let Ok(Some((logo, _))) = self.picture(&address).await
        {
            return Ok(Some(logo));
        }
        let mut problem = None;
        for address in self.homepages(site) {
            match self.on_website(&address).await {
                Ok(Some(logo)) => return Ok(Some(logo)),
                Ok(None) => problem = None,
                Err(error) => {
                    problem.get_or_insert(error);
                }
            }
        }
        problem.map_or(Ok(None), Err)
    }

    fn homepages(&self, site: &str) -> Vec<String> {
        match &self.pretend {
            Some(all) => vec![format!("{all}/{site}/")],
            None => vec![format!("https://{site}/"), format!("https://www.{site}/")],
        }
    }

    /// Where the company says that its logo for mail is. See
    /// [the draft](https://datatracker.ietf.org/doc/draft-brand-indicators-for-message-identification/).
    async fn for_mail(&self, site: &str) -> Option<String> {
        let asking = self.dns.as_ref()?.lookup_txt(format!("default._bimi.{site}."));
        let found = tokio::time::timeout(PATIENCE, asking).await.ok()?.ok()?;
        found.iter().find_map(|record| {
            let whole: Vec<u8> = record.iter().flatten().copied().collect();
            in_record(&String::from_utf8_lossy(&whole))
        })
    }

    async fn on_website(&self, address: &str) -> Result<Option<Logo>, Problem> {
        let first = Url::parse(address).map_err(|_| Problem::NoAddress)?;
        let kinds = HeaderValue::from_static("text/html,application/xhtml+xml;q=0.9,*/*;q=0.1");
        let (links, refusal) = match self.get(address, kinds, MOST_PAGE).await {
            // Whoever pretends to be a company leads people on to the real one, and must not get its logo for that.
            Ok((_, end)) if !are_together(&first, &end) => return Ok(None),
            Ok((page, end)) => (self.links(&String::from_utf8_lossy(&page), &end).await, None),
            // Some let only browsers read their pages, and everybody have their icon.
            Err(refusal @ Problem::Refused { .. }) => (page::usual(&first), Some(refusal)),
            Err(error) => return Err(error),
        };
        let mut small = None;
        for address in page::best_first(links).into_iter().take(TRIES) {
            match self.picture(&address).await {
                Ok(Some((logo, true))) => return Ok(Some(logo)),
                Ok(Some((logo, false))) => {
                    small.get_or_insert(logo);
                }
                Ok(None) => {}
                Err(error) => tracing::debug!("A picture of a website did not arrive: {error}"),
            }
        }
        match refusal {
            Some(refusal) if small.is_none() => Err(refusal),
            _ => Ok(small),
        }
    }

    /// Every picture of itself that a website has.
    async fn links(&self, page: &str, at: &Url) -> Vec<Link> {
        let mut links = page::links(page, at);
        if let Some(manifest) = page::manifest(page, at) {
            let kinds = HeaderValue::from_static("application/manifest+json,application/json;q=0.9,*/*;q=0.1");
            if let Ok((manifest, at)) = self.get(manifest.as_str(), kinds, MOST_PAGE).await {
                links.extend(page::in_manifest(&manifest, &at));
            }
        }
        links.extend(page::usual(at));
        links
    }

    /// With whether it is sharp. Nothing if it is no logo that anybody would recognize.
    async fn picture(&self, address: &str) -> Result<Option<(Logo, bool)>, Problem> {
        let kinds = HeaderValue::from_static("image/svg+xml,image/webp,image/png,image/*;q=0.9,*/*;q=0.1");
        let (body, _) = self.get(address, kinds, MOST_PICTURE).await?;
        let drawn = tokio::task::spawn_blocking(move || draw::draw(&body)).await.ok().flatten();
        Ok(drawn.map(|Drawn { png, print, is_sharp }| (Logo { picture: png, print }, is_sharp)))
    }

    /// What is at an address, and where that was in the end.
    async fn get(&self, address: &str, kinds: HeaderValue, most: usize) -> Result<(Vec<u8>, Url), Problem> {
        let get = async {
            let response = self.internet.get(address, HeaderMap::from_iter([(ACCEPT, kinds)])).await?;
            let (status, end) = (response.status(), response.url().clone());
            if !status.is_success() {
                return Err(Problem::Refused { status, says: String::new() });
            }
            Ok((hub_internet::read(response, most).await?, end))
        };
        let late = |_| Problem::Unreachable("it took too long".into());
        tokio::time::timeout(PATIENCE, get).await.map_err(late)?
    }
}

/// The address in a record such as `v=BIMI1; l=https://example.com/logo.svg; a=`. Somebody can also say that they want no
/// logo.
fn in_record(record: &str) -> Option<String> {
    let mut tags =
        record.split(';').filter_map(|tag| tag.split_once('=')).map(|(name, value)| (name.trim(), value.trim()));
    if !tags.next().is_some_and(|(name, version)| name.eq_ignore_ascii_case("v") && version == "BIMI1") {
        return None;
    }
    let (_, address) = tags.find(|(name, _)| name.eq_ignore_ascii_case("l"))?;
    address.starts_with("https://").then(|| address.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_domain_says_where_its_logo_is() {
        let of = |record: &str| in_record(record);
        assert_eq!(of("v=BIMI1; l=https://shop.example/a.svg; a=;").unwrap(), "https://shop.example/a.svg");
        assert_eq!(of("v=BIMI1;L=https://shop.example/a.svg;avp=brand").unwrap(), "https://shop.example/a.svg");
        for none in ["v=BIMI1; l=; a=;", "v=spf1 -all", "l=https://shop.example/a.svg", "v=BIMI1; l=http://a.example/b"]
        {
            assert_eq!(of(none), None, "{none}");
        }
    }
}
