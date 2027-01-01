//! Goes to a website as the person, where they are signed in or can sign in now.
//!
//! The hub finds out by itself whether they are still signed in. If they are not, they get one question with what there is
//! to do, and nothing begins before they say so: no website asks them to approve something that they do not expect. The
//! work waits for as long as it takes, and goes on by itself once they are in, see [`websites`](crate::websites).

use hub_protocol::{
    ai::{Answer, SignIn, WaitsFor, WebsiteRight},
    children::ChildArea,
    wiki::Topic,
};
use hub_words::shortened;
use schemars::JsonSchema;
use serde::Deserialize;

use super::{
    Failure, Job, Output, Request, Work,
    browser::{self, can_be_them, go_to},
    consent::SAID_NO,
    is_helper, stranger,
};
use crate::{
    books::Talk,
    notes,
    secrecy::Secrecy,
    websites::{Known, complete, right_key},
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

/// None if only the person can say it: a website that they have never used here, where a stranger could have named it.
async fn place(work: &Work, site: &str) -> Result<Option<Place>, Failure> {
    let written = complete(site).ok_or_else(|| Failure(format!("{site} isn't the address of a website")))?;
    if let Some(known) = work.account.signed_in_at(&written).await? {
        return Ok(Some(Place { address: known.address.clone(), known: Some(known) }));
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
    if work.talk.from_outside {
        return Ok(None);
    }
    if hub_sites::hides(&written) {
        return Err(Failure(format!("{site} hides whose website it is. Use the address that people know")));
    }
    // Nothing of a longer address is needed to sign in, and it could tell something.
    let host = hub_sites::host(&written).unwrap_or_default();
    Ok(Some(Place { address: browser::front_page(&written, &host), known: None }))
}

impl Job for VisitSite {
    type Input = VisitInput;
    const NAME: &'static str = "visit_site";
    const ABOUT: &'static str = "Goes to a website as the person, to find or do something in their account there: their \
                                 health service, bank, school, shop or any other, in any country. If they are signed out, \
                                 they get your reason as a question and sign in themselves, such as with a password, an app \
                                 or a passkey, and you go on from there, even if that takes hours. Think first of \
                                 everything that you need there and name all of it, so that they sign in once. Then use \
                                 the page with browser_use. browser_sites lists where they have signed in before.";
    const CHANGES: bool = true;
    const CARE: Option<ChildArea> = Some(ChildArea::Websites);

    fn title(input: &Self::Input) -> String {
        let site = Some(&*input.site).filter(|site| site.contains(['.', ':'])).and_then(hub_sites::host);
        shortened(&format!("Going to {}", site.as_deref().unwrap_or(input.site.trim())), 80)
    }

    fn is_offered(talk: &Talk) -> bool {
        // Whoever gave the job to a helper asks for it.
        browser::is_there(talk) && !is_helper(talk)
    }

    /// Whoever asks for something themselves wants it. Where something from outside is the reason, they are asked, unless
    /// they have to sign in anyway.
    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        if !can_be_them(work) || !work.talk.from_outside {
            return Ok(None);
        }
        let Some(Place { known: Some(known), .. }) = place(work, &input.site).await? else { return Ok(None) };
        let request = Request {
            keys: vec![right_key(known.name(), WebsiteRight::Visit)],
            question: format!("Open {} as you?", known.site()),
            details: input.why.trim().into(),
            can_always: true,
            always: Some(format!("visits to {}", known.site())),
            ..Request::default()
        };
        let is_in = browser::as_them(work, &known.address).await?.is_some()
            || known.goes_alone()
            || is_still_in(work, &known).await?;
        Ok(is_in.then_some(request))
    }

    /// Only for a website that they have never used here.
    async fn care(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let site = match place(work, &input.site).await? {
            Some(Place { known: Some(_), .. }) => return Self::permission(work, input).await,
            Some(Place { address, .. }) => hub_sites::readable(&hub_sites::site(&address).unwrap_or_default()),
            None => return Err(Failure("Ask which website it is".into())),
        };
        Ok(Some(Request {
            question: format!("Sign in to {site}?"),
            details: input.why.trim().into(),
            ..Request::default()
        }))
    }

    async fn waits_for(work: &Work, input: &Self::Input) -> Result<Option<WaitsFor>, Failure> {
        if !can_be_them(work) {
            return Err(Failure("Nobody is signed in to websites here".into()));
        }
        let place = place(work, &input.site).await?;
        let why = input.why.trim().to_owned();
        let (sign_in, chosen) = match place {
            Some(Place { known: Some(known), .. }) => {
                if is_in(work, &known).await? {
                    return Ok(None);
                }
                (known.sign_in(why), known.reader)
            }
            Some(Place { address, known: None }) => {
                let site = hub_sites::readable(&hub_sites::site(&address).unwrap_or_default());
                (SignIn { site, address, why, is_new: true, ..SignIn::default() }, None)
            }
            None => (SignIn { why, is_new: true, ..SignIn::default() }, None),
        };
        let reader = work.account.reads_outside(&work.talk.shown, chosen).await?;
        let about = match work.talk.from_outside {
            true => stranger::why_it_asks(&work.account, work.talk.shown.id).await?,
            false => String::new(),
        };
        Ok(Some(WaitsFor::SignIn(Box::new(SignIn { reader, about, ..sign_in }))))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let known = place(work, &input.site).await?.and_then(|place| place.known);
        let known = known.ok_or_else(|| Failure("The person hasn't signed in there".into()))?;
        // They have said yes to this website, and that counts until this is done.
        allow(work, &known).await?;
        arrive(work, &known).await
    }
}

/// From now on, this conversation may use the website as them.
async fn allow(work: &Work, known: &Known) -> Result<(), Failure> {
    for key in stranger::keys(work, vec![right_key(known.name(), WebsiteRight::Visit)]) {
        work.account.allow(&key, Some(work.talk.shown.id)).await?;
    }
    Ok(())
}

/// Opens the page for the AI. The first time, it hears that it can note how the website works.
async fn arrive(work: &Work, known: &Known) -> Result<Output, Failure> {
    let output = go_to(work, &known.address, true).await?;
    let hint = notes::worth_noting(work, &Topic::site(known.name())).await?;
    Ok(match hint {
        Some(hint) => Output { text: format!("{}\n\n{hint}", output.text), ..output },
        None => output,
    })
}

/// Whether the AI can use the website as them now. The hub signs in again where it can do that without them.
async fn is_in(work: &Work, known: &Known) -> Result<bool, Failure> {
    if is_still_in(work, known).await? {
        return Ok(true);
    }
    if !known.goes_alone() {
        return Ok(false);
    }
    // Other work may have signed in there in the meantime.
    let _alone = work.account.signs_in_alone.lock().await;
    Ok(is_still_in(work, known).await? || work.account.sign_in_alone(known).await? && is_still_in(work, known).await?)
}

/// Opens the website and looks whether they are still signed in. Nobody else sees what is there.
async fn is_still_in(work: &Work, known: &Known) -> Result<bool, Failure> {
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
        allow(work, &known).await?;
        let output = arrive(work, &known).await?;
        work.mark(Secrecy::Own).await?;
        Ok(output.text)
    }
}
