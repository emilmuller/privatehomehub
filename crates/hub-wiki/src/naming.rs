//! What a person names as a source themselves: anything that the hub keeps, or a page on the web.

use std::time::Duration;

use hub_index::Key;
use hub_internet::reqwest::Url;
use hub_protocol::wiki::{NewWikiSource, WikiSource};

use crate::{Evidence, Result, Sight, Wiki, WikiError, keeper::Known, refused, sources};

/// Whoever adds a page is waiting for it.
const PATIENCE: Duration = Duration::from_secs(10);

impl Wiki {
    /// Makes something a source that a line can name. If no line does by the next day, it goes again.
    pub async fn add_source(&self, new: &NewWikiSource) -> Result<WikiSource> {
        let evidence = match new {
            NewWikiSource::Thing { source, .. } if !self.index().is_evidence(source) => {
                return Err(refused(
                    "Pages and conversations with the assistant can't be sources. To link to a page, write its name in \
                     double brackets, such as [[Kitchen]]",
                ));
            }
            NewWikiSource::Thing { source, id } => Evidence::Thing(Key::new(source.clone(), *id)),
            NewWikiSource::Web { address } => self.page_on_the_web(address).await?,
        };
        let Known { mut source, is_there, .. } = self.evidence(&evidence, Sight::All).await.map_err(|error| {
            let WikiError::Refused(_) = error else { return error };
            refused(match self.is_shared {
                true => "Not everyone who can see this page can see that. Share it first, or choose something else",
                false => "This is no longer available, or the assistant isn't allowed to read it",
            })
        })?;
        if !is_there {
            let mut on = self.pool.acquire().await?;
            source.id = sources::add(&mut on, &source).await?;
        }
        Ok(source.shown())
    }

    /// The page with what it says now. One that cannot be read, such as behind a sign-in, is a source as well: people can
    /// still open it.
    async fn page_on_the_web(&self, address: &str) -> Result<Evidence> {
        let url = web_address(address).ok_or_else(|| refused("This is not a web address"))?;
        let read = tokio::time::timeout(PATIENCE, self.all.0.internet.page(url.as_str())).await;
        let page = read.ok().and_then(|read| {
            read.inspect_err(|why| tracing::info!("A page that somebody named as a source cannot be read: {why}")).ok()
        });
        let page = page.unwrap_or_default();
        let title = if page.title.is_empty() { in_short(&url) } else { page.title };
        Ok(Evidence::Web { address: url.into(), title, text: page.text })
    }
}

/// What somebody typed or pasted, if it leads to the web. Nobody types `https://`.
fn web_address(typed: &str) -> Option<Url> {
    let typed = typed.trim();
    let url = match Url::parse(typed) {
        Ok(url) if url.has_host() => url,
        _ => Url::parse(&format!("https://{typed}")).ok()?,
    };
    let is_complete = url.host_str().is_some_and(|host| host.contains('.') || host.contains(':'));
    // An email address looks like one with a name to sign in with, and such a name has no place in the wiki either.
    let is_open = url.username().is_empty() && url.password().is_none();
    let is_web = matches!(url.scheme(), "http" | "https") && !typed.contains(char::is_whitespace);
    (is_web && is_open && is_complete).then_some(url)
}

/// The address the way people say it.
fn in_short(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    format!("{}{}", host.strip_prefix("www.").unwrap_or(host), url.path().trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_known_however_they_are_typed() {
        let typed = |typed| web_address(typed).map(String::from);
        assert_eq!(typed("www.vg.no/sport").as_deref(), Some("https://www.vg.no/sport"));
        assert_eq!(typed(" http://192.168.1.4:8080/ ").as_deref(), Some("http://192.168.1.4:8080/"));
        assert_eq!(typed("nas.local:5001/doc").as_deref(), Some("https://nas.local:5001/doc"));
        for wrong in ["", "kitchen", "the vg.no page", "file:///etc/passwd", "javascript:alert(1)", "mailto:a@b.no"] {
            assert_eq!(typed(wrong), None, "{wrong}");
        }
        let url = Url::parse("https://www.vg.no/sport/").unwrap();
        assert_eq!(in_short(&url), "vg.no/sport");
    }
}
