//! Goes to a website as the person, where they are signed in or can sign in now.
//!
//! The hub finds out by itself whether they are still signed in. If they are not, they get one question with what there is
//! to do, and nothing begins before they say so: no website asks them to approve something that they do not expect. The
//! work waits for as long as it takes, and goes on by itself once they are in, see [`websites`](crate::websites).

use hub_protocol::ai::{Answer, SignIn, WaitsFor};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{
    Failure, Job, Output, Work,
    browser::{self, acts_as_them, go_to},
    consent::SAID_NO,
    is_helper,
};
use crate::{
    books::Talk,
    secrecy::Secrecy,
    websites::{Known, complete},
};

#[derive(Deserialize, JsonSchema)]
pub struct VisitInput {
    /// The website, such as `example.com`.
    site: String,
    /// What you will do there, for the person, in one sentence that names everything, such as “Read the new letter about
    /// your appointment and put the time in your calendar”.
    why: String,
}

pub struct VisitSite;

/// Where they mean, and what is known about it.
struct Place {
    address: String,
    known: Option<Known>,
}

async fn place(work: &Work, site: &str) -> Result<Place, Failure> {
    let written = complete(site).ok_or_else(|| Failure(format!("{site} isn't the address of a website")))?;
    if let Some(known) = work.account.signed_in_at(&written).await? {
        return Ok(Place { address: known.address.clone(), known: Some(known) });
    }
    let wanted = hub_sites::site(&written).unwrap_or_default();
    let alike = work.account.websites().await?.into_iter().find(|one| hub_sites::are_alike(&one.site, &wanted));
    if let Some(one) = alike {
        return Err(Failure(format!(
            "{site} only looks like {}, where the person signs in, and belongs to somebody else. Don't go there, and tell \
             them",
            one.site
        )));
    }
    if hub_sites::hides(&written) {
        return Err(Failure(format!("{site} hides whose website it is. Use the address that people know")));
    }
    // Nothing of a longer address is needed to sign in, and it could tell something.
    let host = hub_sites::host(&written).unwrap_or_default();
    Ok(Place { address: browser::front_page(&written, &host), known: None })
}

impl Job for VisitSite {
    type Input = VisitInput;
    const NAME: &'static str = "visit_site";
    const ABOUT: &'static str = "Goes to a website as the person, to find or do something in their account there: their \
                                 health service, bank, school, shop or any other. If they are signed out, they get your \
                                 reason as a question and sign in themselves, mostly by approving it on their phone, and \
                                 you go on from there, even if that takes hours. Think first of everything that you need \
                                 there and name all of it, so that they sign in once. Then use the page with \
                                 browser_use. browser_sites lists where they have signed in before.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        format!("Going to {}", input.site.trim())
    }

    fn is_offered(talk: &Talk) -> bool {
        // Whoever gave the job to a helper asks for it.
        browser::is_there(talk) && !is_helper(talk)
    }

    async fn waits_for(work: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        if !acts_as_them(work) {
            return Err(Failure("Nobody is signed in to websites here".into()));
        }
        let place = place(work, &input.site).await?;
        let why = input.why.trim().to_owned();
        let sign_in = match &place.known {
            Some(known) if is_in(work, known).await? => return Ok(None),
            Some(known) => known.sign_in(why),
            None => SignIn {
                site: hub_sites::readable(&hub_sites::site(&place.address).unwrap_or_default()),
                address: place.address,
                why,
                is_new: true,
                ..SignIn::default()
            },
        };
        let chosen = place.known.and_then(|known| known.reader);
        let reader = work.account.reads_outside(&work.talk.shown, chosen).await?;
        Ok(Some(WaitsFor::SignIn(Box::new(SignIn { reader, ..sign_in }))))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let place = place(work, &input.site).await?;
        go_to(work, &place.address, true).await
    }
}

/// Opens the website and looks whether they are still signed in. Nobody else sees what is there.
async fn is_in(work: &Work, known: &Known) -> Result<bool, Failure> {
    let tab = browser::open_as_them(work, known).await?;
    let mut tab = tab.lock().await;
    tab.go_to(&known.address).await?;
    Ok(!tab.asks_to_sign_in(known.way.as_ref()).await?)
}

impl VisitSite {
    /// Goes on when somebody has signed in, or does not want to. `answer` is None if they wrote something else instead.
    pub async fn end(work: &Work, sign_in: &SignIn, answer: Option<Answer>) -> Result<String, Failure> {
        match answer {
            Some(Answer::AllowOnce) => {}
            Some(Answer::Deny { text } | Answer::Text { text }) if !text.trim().is_empty() => {
                return Err(Failure(format!("The person didn't sign in and wrote: {}", text.trim())));
            }
            Some(_) => return Err(Failure(format!("{SAID_NO}. Do without it, or tell them what is left to do."))),
            None => return Err(Failure("The person didn't sign in but wrote something else, see below.".into())),
        }
        let still_out = || Failure("The person was there, but the website still asks to sign in. Tell them".into());
        let known = work.account.signed_in_at(&sign_in.address).await?.ok_or_else(still_out)?;
        if !is_in(work, &known).await? {
            return Err(still_out());
        }
        let output = go_to(work, &known.address, true).await?;
        work.mark(Secrecy::Own).await?;
        Ok(output.text)
    }
}
