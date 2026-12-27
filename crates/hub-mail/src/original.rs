//! The mail that goes out below what somebody writes, because they answer it or pass it on.
//!
//! It goes out the way it came, with its colours and pictures. A style sheet would also change the words above it, so what
//! it says is put into each element instead. What only counts readers is not in it any more, see [`crate::page`].

use std::sync::LazyLock;

use css_inline::{CssInliner, KeepUninlinedCss, TagHandling};
use hub_protocol::mail::MailPage;
use jiff::tz::TimeZone;
use regex_lite::{Captures, Regex};
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{
    Mail, MailError, Reader, Result, earlier,
    page::{NUMBER, Page, Picture, STYLES},
    store::{DraftRow, MailRow, Store},
    sync::Stopped,
    write::{escaped, from_markdown},
};

/// What stands below a draft.
#[derive(Debug, Clone, FromRow)]
pub struct Original {
    /// What only counts on some screens is in style sheets at its beginning.
    html: String,
    pictures: Json<Vec<Picture>>,
    plain: String,
}

/// The same as a part of a mail that goes out.
#[derive(Debug, Default)]
pub struct Below {
    /// For the head of the page.
    pub styles: String,
    pub html: String,
    pub plain: String,
    /// The names that the page has for the pictures that go with it, their types, and what is in them.
    pub pictures: Vec<(String, String, Vec<u8>)>,
}

static ITS_BODY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<body((?:\s+[^\s="'>]+(?:="[^"]*")?)*)\s*>(.*)</body>"#).expect("the pattern is right")
});
static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\sbgcolor="([^";]*)""#).expect("the pattern is right"));
static STYLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\sstyle="([^"]*)""#).expect("the pattern is right"));

/// A whole page as something that can stand within another one, and still looks the same.
fn within(html: &str) -> String {
    let html = html.replace(earlier::MARK, "");
    let inliner = CssInliner::options()
        .style_tags(TagHandling::Inline)
        .link_tags(TagHandling::Remove)
        .keep_uninlined_css(KeepUninlinedCss::UsedAtRules)
        .build();
    let html = inliner.inline(&html).unwrap_or(html);
    let styles: String = STYLES.find_iter(&html).map(|found| found.as_str()).collect();
    let html = STYLES.replace_all(&html, "");
    let Some(body) = ITS_BODY.captures(&html) else { return format!("{styles}{html}") };
    // Only a body has a colour like this.
    let of = |pattern: &Regex| pattern.captures(&body[1]).map(|found| found[1].to_owned());
    let color = of(&COLOR).map(|color| format!("background-color: {color}; ")).unwrap_or_default();
    let rest = STYLE.replace(&body[1], "");
    let rest = COLOR.replace(&rest, "");
    let style = format!("{color}{}", of(&STYLE).unwrap_or_default());
    let style = if style.is_empty() { style } else { format!(" style=\"{style}\"") };
    format!("{styles}<div{rest}{style}>{}</div>", &body[2])
}

/// The line above an earlier mail. Everybody can read a date like this, whatever their language is.
fn introduction(mail: &MailRow, zone: &TimeZone) -> String {
    format!("{}, {}:", zone.to_datetime(mail.at.to_jiff()).strftime("%Y-%m-%d %H:%M"), mail.sender.0)
}

impl Original {
    /// `page` is what the mail looks like, if it is more than words.
    fn new(mail: &MailRow, page: Option<Page>, is_passed_on: bool, zone: &TimeZone) -> Self {
        let whole = [mail.body.as_str(), mail.quoted.as_str()].join("\n\n");
        let whole = whole.trim();
        let (page, pictures) =
            page.map_or_else(|| (from_markdown(whole), vec![]), |page| (within(&page.html), page.pictures));
        let (html, plain) = if is_passed_on {
            let to: Vec<_> = mail.receivers.iter().map(ToString::to_string).collect();
            let head = [
                "---------- Forwarded message ----------".to_owned(),
                format!("From: {}", mail.sender.0),
                format!("Date: {}", zone.to_datetime(mail.at.to_jiff()).strftime("%Y-%m-%d %H:%M")),
                format!("Subject: {}", mail.subject),
                format!("To: {}", to.join(", ")),
            ];
            let above: Vec<_> = head.iter().map(|line| escaped(line)).collect();
            let html = format!("<div class=\"gmail_quote\"><p>{}</p>{page}</div>", above.join("<br>"));
            (html, format!("{}\n\n{whole}", head.join("\n")))
        } else {
            let above = introduction(mail, zone);
            // Many programs only draw the line beside it if somebody says how.
            let html = format!(
                "<div class=\"gmail_quote\"><div>{}</div><blockquote type=\"cite\" class=\"gmail_quote\" \
                 style=\"margin: 0 0 0 0.8ex; border-left: 1px solid #ccc; padding-left: 1ex\">{page}</blockquote></div>",
                escaped(&above)
            );
            let quoted: Vec<_> = whole.lines().map(|line| format!("> {line}")).collect();
            (html, format!("{above}\n{}", quoted.join("\n")))
        };
        // Its style sheets stand before everything else, wherever they were.
        let styles: String = STYLES.find_iter(&html).map(|found| found.as_str()).collect();
        let html = format!("{styles}{}", STYLES.replace_all(&html, ""));
        Self { html, pictures: Json(pictures), plain }
    }

    /// `own` has the pictures that came with the mail, by their ids. The others stay where they are.
    fn below(self, own: &[(String, Vec<u8>)]) -> Below {
        let name = |picture: &Picture| format!("{}@homehub", picture.id);
        let with_places = |html: &str, is_sheet: bool| {
            let place = |found: &Captures<'_>| {
                let picture = found[2].parse::<usize>().ok().and_then(|number| self.pictures.get(number));
                let place = match picture {
                    Some(Picture { from: Some(from), .. }) => {
                        let from =
                            [(' ', "%20"), ('"', "%22"), ('\'', "%27"), ('(', "%28"), (')', "%29"), ('<', "%3C")]
                                .iter()
                                .fold(from.clone(), |from, (sign, code)| from.replace(*sign, code));
                        if is_sheet { from } else { from.replace('&', "&amp;") }
                    }
                    Some(picture) => format!("cid:{}", name(picture)),
                    None => String::new(),
                };
                format!("{}{place}", &found[1])
            };
            NUMBER.replace_all(html, place).into_owned()
        };
        let styles: String = STYLES.find_iter(&self.html).map(|found| found.as_str()).collect();
        let ours = self.pictures.iter().filter(|picture| picture.from.is_none());
        let pictures = ours.filter_map(|picture| {
            let (_, content) = own.iter().find(|(id, _)| *id == picture.id)?;
            let kind = image::guess_format(content).map_or("application/octet-stream", |format| format.to_mime_type());
            Some((name(picture), kind.to_owned(), content.clone()))
        });
        Below {
            styles: with_places(&styles, true),
            html: with_places(&STYLES.replace_all(&self.html, ""), false),
            pictures: pictures.collect(),
            plain: self.plain,
        }
    }
}

impl Store {
    async fn original(&self, draft: Uuid) -> Result<Option<Original>> {
        Ok(sqlx::query_as("select html, pictures, plain from draft_originals where draft = $1")
            .bind(draft)
            .fetch_optional(&self.pool)
            .await?)
    }

    /// The first one stays, so what somebody has looked at is what goes out.
    async fn keep_original(&self, draft: Uuid, original: &Original) -> Result<()> {
        sqlx::query(
            "insert into draft_originals (draft, html, pictures, plain) values ($1, $2, $3, $4) on conflict do nothing",
        )
        .bind(draft)
        .bind(&original.html)
        .bind(&original.pictures)
        .bind(&original.plain)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

impl Mail {
    /// What goes out below a draft if somebody wants that. `None` if there is nothing.
    pub(crate) async fn original(
        &self,
        user: Uuid,
        store: &Store,
        draft: &DraftRow,
    ) -> Result<Option<Original>, Stopped> {
        if let Some(original) = store.original(draft.id).await? {
            return Ok(Some(original));
        }
        let Some(mail) = draft.answers.or(draft.passes_on) else { return Ok(None) };
        let mail = match store.mail(mail).await {
            Err(MailError::NotFound) => return Ok(None),
            mail => mail?,
        };
        let page = match self.has_page(user, store, &mail).await {
            Ok(true) => store.page(mail.id).await?,
            // The service does not have it any more. Its words are here.
            Ok(false) | Err(Stopped::Here(_)) => None,
            Err(stopped) => return Err(stopped),
        };
        let page = page.map(|page| Page { html: page.html, pictures: page.pictures.0, own: vec![], trackers: vec![] });
        let (zone, is_passed_on) = (self.zone().await, draft.passes_on.is_some());
        let original = tokio::task::spawn_blocking(move || Original::new(&mail, page, is_passed_on, &zone)).await;
        let original = original.map_err(|_| MailError::Invalid("The original email can't be read".into()))?;
        store.keep_original(draft.id, &original).await?;
        Ok(Some(original))
    }

    /// The same, ready to go out.
    pub(crate) async fn below(&self, user: Uuid, store: &Store, draft: &DraftRow) -> Result<Option<Below>, Stopped> {
        let Some(original) = self.original(user, store, draft).await? else { return Ok(None) };
        let own: Vec<&str> =
            original.pictures.iter().filter(|one| one.from.is_none()).map(|one| one.id.as_str()).collect();
        let own = store.own_pictures(&own).await?;
        Ok(Some(original.below(&own)))
    }

    /// What goes out below a draft, for somebody who wants to see it first.
    pub async fn draft_original(&self, reader: Reader, draft: Uuid) -> Result<MailPage> {
        let store = self.open(reader).await?;
        let row = store.draft_row(draft).await?;
        let original = self.original(reader.user, &store, &row).await?.ok_or(MailError::NotFound)?;
        Ok(MailPage {
            pictures: original.pictures.len() as u32,
            html: original.html,
            holds_back: false,
            reaches_out: false,
            trackers: vec![],
            has_earlier: false,
        })
    }

    /// One of the pictures in it. None that somebody has decided not to load.
    pub async fn draft_picture(&self, reader: Reader, draft: Uuid, number: u32) -> Result<Vec<u8>> {
        let store = self.open(reader).await?;
        let row = store.draft_row(draft).await?;
        let original = store.original(draft).await?.ok_or(MailError::NotFound)?;
        let picture = original.pictures.get(number as usize).ok_or(MailError::NotFound)?;
        let loads = match row.answers.or(row.passes_on) {
            Some(mail) => store.page(mail).await?.is_some_and(|page| page.loads),
            None => false,
        };
        self.picture_of(reader, &store, picture, loads).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn below(html: &str, own: Vec<(String, Vec<u8>)>) -> Below {
        let page = Page::new(html, own).unwrap();
        let original = Original { html: within(&page.html), pictures: Json(page.pictures), plain: String::new() };
        original.below(&page.own)
    }

    #[test]
    fn a_page_looks_the_same_within_another_one() {
        let png = b"\x89PNG\r\n\x1a\n".to_vec();
        let below = below(
            "<html><head><style>body { font-family: Arial } p.sale { color: red } @media (max-width: 600px) { .sale { \
             font-size: 20px; background: url(https://shop.example/a.png?x=1&y=2) } .gone { color: blue } }</style></head>
             <body bgcolor=\"#ffeecc\" class=all style=\"margin: 0\"><p class=sale>50 %</p><p>Hello</p>
             <img src=\"https://shop.example/b.png?x=1&amp;y=2\"><img src=\"cid:logo@shop\"></body></html>",
            vec![("logo@shop".into(), png.clone())],
        );
        let html = &below.html;
        assert!(
            html.contains("<p class=\"sale\" style=\"color: red;\">50 %</p>") && html.contains("<p>Hello</p>"),
            "{html}"
        );
        assert!(
            html.contains("<div class=\"all\" style=\"background-color: #ffeecc; ") && !html.contains("<body"),
            "{html}"
        );
        assert!(html.contains("font-family: Arial") && html.contains("margin: 0"), "{html}");
        assert!(html.contains("src=\"https://shop.example/b.png?x=1&amp;y=2\""), "{html}");
        assert!(!html.contains("<style") && !html.contains("picture:"), "{html}");
        // What depends on the screen cannot be anywhere else.
        assert!(below.styles.contains("@media") && below.styles.contains("url(https://shop.example/a.png?x=1&y=2)"));
        assert!(!below.styles.contains(".gone") && !below.styles.contains("Arial"), "{}", below.styles);
        let [(name, kind, content)] = &below.pictures[..] else { panic!("{:?}", below.pictures) };
        assert!(html.contains(&format!("src=\"cid:{name}\"")), "{html}");
        assert_eq!((kind.as_str(), content), ("image/png", &png));
    }

    #[test]
    fn nobody_can_bring_the_hub_down_with_a_page() {
        for html in [
            format!("<p>Hello</p>{}", "<div>".repeat(1900)),
            format!("<style>{}</style>{}", "a > b ~ c { color: red }\n".repeat(5_000), "<p>Hello</p>".repeat(5000)),
            format!("<style>{}</style><p>Hello</p>", "a > b ~ c { color: red }\n".repeat(20_000)),
            "<style>@media { p { color: red }</style><p>Hello".to_owned(),
            "<style>p { color: \"red }</style><body<p>Hello</body></body>".to_owned(),
            String::new(),
        ] {
            let below = below(&html, vec![]);
            assert_eq!(below.html.contains("Hello"), html.contains("Hello"), "{}", &html[..html.len().min(80)]);
        }
    }
}
