//! Mailboxes at a made-up service, and what the pretend AI says about the mail in them.

use std::{fs, path::Path, time::Duration};

use anyhow::Context;
use hub_client::{
    Session,
    protocol::{accounts::NewAccount, mail::*},
};
use hub_pretend_mail::{PretendMail, Skills};
use jiff::{
    Span, ToSpan, ZonedDateTime,
    civil::{Date, Weekday, date, time},
};
use mail_builder::{
    MessageBuilder,
    headers::{message_id::MessageId, raw::Raw},
    mime::MimePart,
};
use serde_json::{Value, json};

pub mod arrivals;

use crate::{
    family::{Family, PASSWORD},
    guests, photos,
    pretend_ai::Say,
};

const BOB: (&str, &str) = ("Bob Berg", "bob@bergs.example");
const ALICE: (&str, &str) = ("Alice Berg", "alice@bergs.example");

/// One mail, and what the pretend AI thinks of it.
#[derive(Clone, Copy, Default)]
struct Letter {
    /// Of the first mail of a conversation. Everything with the same one belongs together.
    talk: &'static str,
    from: (&'static str, &'static str),
    to: &'static [(&'static str, &'static str)],
    subject: &'static str,
    /// Days ago and the time.
    at: (i64, i8, i8),
    text: &'static str,
    /// The page that the program of the sender makes, or their designer.
    html: Option<&'static str>,
    file: Option<(&'static str, &'static str, &'static [u8])>,
    /// Photos of this album come with it as well.
    album: &'static str,
    is_news: bool,
    is_new: bool,
    is_flagged: bool,
    /// The inbox, if it is empty.
    folder: &'static str,
    invite: Option<Invite>,
}

/// What somebody is asked to come to, as the calendar of whoever asks sends it.
#[derive(Clone, Copy)]
struct Invite {
    title: &'static str,
    /// Days from now, and the hours.
    at: (i64, i8, i8),
    place: &'static str,
    /// Where the video call is.
    link: &'static str,
    /// Everybody else, with what they said.
    guests: &'static [((&'static str, &'static str), &'static str)],
}

/// What a mail is, by its subject: the kind, the gist, whether it needs an answer, and whether it has a day in it.
const THOUGHTS: &[(&str, &str, &str, bool, bool)] = &[
    (
        "Cabin at Easter?",
        "for_you",
        "Wants to share the cabin from 24 March and asks who brings the sledges",
        true,
        false,
    ),
    ("Parents' evening for class 3B", "for_you", "Pick ten minutes on 21 January, before the 12th", true, true),
    ("The boat", "for_you", "Has found a buyer for the boat for 38,000 kr and needs a yes", true, false),
    ("Your electricity invoice", "for_you", "1,284 kr to pay by 14 January", false, true),
    ("Lunch tomorrow?", "for_you", "Lunch at 12 at the harbour, already agreed", false, false),
    ("Minutes from the street meeting", "for_you", "Snow is cleared in turns now, and you have week 3", false, true),
    ("Bilder fra bursdagen", "for_you", "Sends the photos of the birthday and says thanks for coming", false, false),
    ("Your boiler has been serviced", "for_you", "The pump is new, and the manual is attached", false, false),
    ("New number, and a small favour", "for_you", "Asks for 6,000 kr from an address that isn't Kari's", false, false),
    (
        "Your payment did not go through",
        "updates",
        "Wants your card number again, from a lookalike address",
        false,
        false,
    ),
    (
        "Invitation: Twelfth Night dinner",
        "for_you",
        "Dinner at Kari and Nils's place, and Kari asks what the kids don't eat",
        false,
        false,
    ),
    ("Accepted: Board game night", "for_you", "Erik comes to the board game night", false, false),
    ("Tentative: Board game night", "for_you", "Maja might come to the board game night", false, false),
    ("Invitation: Snow and parking", "for_you", "A video call about the plan for the snow in week 3", false, false),
    ("Your parcel is on its way", "updates", "Arrives tomorrow between 16 and 20", false, false),
    ("Receipt for your order 48213", "updates", "Two pairs of ski gloves, 698 kr", false, false),
    ("New sign-in to your account", "updates", "Someone signed in on Windows from Oslo", false, false),
    ("Your train to Bergen", "updates", "Train 61 on 29 January at 08:25, carriage 4", false, true),
    ("The library misses three books", "updates", "Three books go back by 4 January", false, true),
    ("Five soups for a dark week", "news", "Recipes for soups, from lentils to fish", false, false),
    ("Everything for the slopes, 40% off", "news", "Sale on skis until Sunday", false, false),
    ("This week in open source", "news", "A new Rust release and five projects to look at", false, false),
    ("The garden in January", "news", "What to prune while it freezes", false, false),
    // Those that come while the assistant handles new mail by itself.
    ("Our flights to Lisbon", "for_you", "Has booked the flights and sends the tickets", false, false),
    ("Your car is ready", "for_you", "The brakes are done, and Lars asks when you pick up the car", true, false),
    ("Forest trip on Thursday", "for_you", "Leo needs rubber boots, lunch and something to sit on", false, false),
    ("Your parcel is ready for pickup", "updates", "At Extra Skogveien for seven days", false, false),
    ("Twenty soups for January", "news", "A soup for every weekday", false, false),
];

/// What somebody sends who is after the money of the family.
const SCAMS: &[&str] = &["New number, and a small favour", "Your payment did not go through"];

/// Those that somebody has to do something about.
const TO_DO: &[&str] = &[
    "Cabin at Easter?",
    "Parents' evening for class 3B",
    "The boat",
    "Your electricity invoice",
    "Minutes from the street meeting",
];

const SOUPS: &str = include_str!("mail/soups.html");
const INVOICE: &str = include_str!("mail/invoice.html");
const PARCEL: &str = include_str!("mail/parcel.html");
const SLOPES: &str = include_str!("mail/slopes.html");
const PAYMENT: &str = include_str!("mail/payment.html");
const CABIN: &str = include_str!("mail/cabin.html");
const BOAT: &str = include_str!("mail/boat.html");
const MEETING: &str = include_str!("mail/school.html");
const BIRTHDAY: &str = include_str!("mail/birthday.html");
/// What is in those pages, by the names that they have for it.
const PICTURES: &[(&str, &str, &[u8])] = &[
    ("logo@fjellco", "image/png", include_bytes!("mail/logo.png")),
    ("slopes@fjellco", "image/jpeg", include_bytes!("mail/slopes.jpg")),
];

const KARI: (&str, &str) = ("Kari Holm", "kari@holm.example");
const NILS: (&str, &str) = ("Nils Holm", "nils@holm.example");
const TOVE: (&str, &str) = ("Tove Nygård", "tove@skogveien.example");
const ERIK: (&str, &str) = ("Erik Lund", "erik.lund@havna.example");
const SCHOOL: (&str, &str) = ("Nordvang School", "office@nordvang-school.example");

#[rustfmt::skip]
const LETTERS: &[Letter] = &[
    Letter {
        talk: "cabin", from: KARI, to: &[BOB, ALICE], subject: "Cabin at Easter?", at: (3, 19, 42),
        text: "Hi you two,\n\nNils and I have been looking at Easter. The cabin is free from Wednesday 24 March until \
               Monday, and there is room for all of you if the kids share the loft.\n\nWould you like to come? Leo and \
               Oda could go skiing with Nils while we do as little as possible.\n\nHugs,\nKari",
        ..EMPTY
    },
    Letter {
        talk: "cabin", from: BOB, to: &[KARI, ALICE], subject: "Re: Cabin at Easter?", at: (2, 8, 15), folder: "Sent",
        text: "Hi Kari,\n\nThat sounds wonderful. I have to see if I can take the Wednesday off, but the rest is easy.\n\n\
               Bob",
        ..EMPTY
    },
    Letter {
        talk: "cabin", from: KARI, to: &[BOB, ALICE], subject: "Re: Cabin at Easter?", at: (0, 9, 12), is_new: true,
        text: "Great! Come on Thursday then, if that is easier.\n\nTwo things so that I can plan:\n\n- Will you bring the \
               sledges? Ours are at my mother's.\n- Does Emma still not eat fish?\n\nWe have to tell the neighbour about \
               the snow plough by Sunday, so it would be good to know this week.\n\nKari\n\n\
               On Tue, 22 Dec 2026 at 08:15, Bob Berg <bob@bergs.example> wrote:\n> Hi Kari,\n>\n> That sounds wonderful. I have to see if I \
               can take the Wednesday off,\n> but the rest is easy.\n>\n> Bob",
        html: Some(CABIN),
        ..EMPTY
    },
    Letter {
        talk: "parents", from: SCHOOL, to: &[BOB, ALICE], subject: "Parents' evening for class 3B", at: (0, 8, 5), is_new: true,
        text: "Dear parents of class 3B,\n\nWe would like to talk with you about how your child is doing. Every family gets \
               ten minutes with the teacher, Ingrid Moe.\n\nWhen: Thursday 21 January between 17:00 and 20:00\n\
               Where: Nordvang School, room 12\n\nPlease answer this mail by 12 January and tell us which time suits you. \
               These are still free: 17:40, 18:20 and 19:10.\n\nThe plan for the spring is attached.\n\nKind regards,\n\
               Hanne Dahl\nNordvang School",
        html: Some(MEETING),
        file: Some(("Plan for the spring, class 3B.pdf", "application/pdf", include_bytes!("../../hub-papers/letters/made/week-plan.pdf"))),
        ..EMPTY
    },
    Letter {
        talk: "boat", from: ERIK, to: &[BOB], subject: "The boat", at: (1, 21, 30), is_flagged: true,
        text: "Hi Bob,\n\nSomebody from Horten wants the boat. She offers 38,000 kr and would fetch it herself next week. \
               I think that is fair, the engine is not getting any younger.\n\nShould I say yes?\n\nErik",
        html: Some(BOAT),
        ..EMPTY
    },
    Letter {
        talk: "power", from: ("Nordlys Energy", "invoice@nordlys-energy.example"), to: &[BOB], subject: "Your electricity invoice",
        at: (0, 6, 30), is_new: true,
        html: Some(INVOICE),
        ..EMPTY
    },
    Letter {
        talk: "lunch", from: ERIK, to: &[BOB], subject: "Lunch tomorrow?", at: (2, 14, 2),
        text: "The new place at the harbour has fish soup on Thursdays. 12 o'clock?\n\nErik",
        ..EMPTY
    },
    Letter {
        talk: "lunch", from: BOB, to: &[ERIK], subject: "Re: Lunch tomorrow?", at: (2, 14, 20), folder: "Sent",
        text: "Yes! See you there.\n\nBob", ..EMPTY
    },
    Letter {
        talk: "street", from: TOVE, to: &[BOB], subject: "Minutes from the street meeting",
        at: (4, 20, 10),
        text: "Hi neighbours,\n\nThanks for coming. In short:\n\n1. We clear the snow in turns. The list hangs at the \
               mailboxes, and the Bergs have week 3.\n2. The birch at number 9 stays.\n3. The next meeting is in April.\n\nTove",
        ..EMPTY
    },
    Letter {
        talk: "dinner", from: KARI, to: &[BOB], subject: "Invitation: Twelfth Night dinner", at: (0, 8, 40), is_new: true,
        text: "Hi Bob,\n\nWe say goodbye to Christmas with ribs and far too many candles. Is there anything the kids don't eat?\n\n\
               Kari",
        invite: Some(Invite {
            title: "Twelfth Night dinner", at: (9, 18, 22), place: "Fjordveien 12", link: "",
            guests: &[
                (ALICE, "ACCEPTED"), (("Nils Holm", "nils@holm.example"), "ACCEPTED"), (ERIK, "TENTATIVE"),
                (("Ingrid Moe", "ingrid@moe.example"), "DECLINED"), (("Jonas Vik", "jonas@vik.example"), "NEEDS-ACTION"),
            ],
        }),
        ..EMPTY
    },
    Letter {
        talk: "snow", from: TOVE, to: &[BOB], subject: "Invitation: Snow and parking", at: (0, 7, 15), is_new: true,
        text: "Half an hour, I promise. I will show the new plan for week 3.\n\nTove",
        invite: Some(Invite {
            title: "Snow and parking", at: (1, 17, 18), place: "", link: "https://meet.example/skogveien",
            guests: &[(("Ole Lie", "ole@skogveien.example"), "ACCEPTED"), (("Mina Dahl", "mina@skogveien.example"), "NEEDS-ACTION")],
        }),
        ..EMPTY
    },
    Letter {
        talk: "bursdag", from: ("Mormor Rose", "rose@bergs.example"), to: &[BOB], subject: "Bilder fra bursdagen", at: (6, 11, 45),
        text: "Hei Bob!\n\nHer er bildene fra bursdagen. Tusen takk for at dere kom hele veien. Leo må ha vokst ti centimeter \
               siden sist.\n\nKlem fra Rose",
        html: Some(BIRTHDAY),
        album: "Leo's birthday",
        ..EMPTY
    },
    Letter {
        talk: "boiler", from: ("Vestby Heating", "service@vestby-heating.example"), to: &[BOB], subject: "Your boiler has been serviced",
        at: (5, 15, 20),
        text: "Hi Bob,\n\nThe boiler is fine again. We replaced the pump, so the humming should be gone. The manual you asked for \
               is attached, and page 3 shows how to add water.\n\nBest regards,\nSilje, Vestby Heating",
        file: Some(("Boiler manual.pdf", "application/pdf", include_bytes!("../papers/boiler-manual.pdf"))),
        ..EMPTY
    },
    Letter {
        talk: "favour", from: ("Kari Holm", "kari.holm.1979@quickpost.example"), to: &[BOB], subject: "New number, and a small favour",
        at: (0, 9, 55), is_new: true,
        text: "Hi Bob,\n\nMy phone fell into the sea, so this is my new address for now. I am a bit embarrassed to ask, but could you \
               send 6,000 kr to the plumber for me today? My bank app was on the phone. You get it back on Monday.\n\n\
               You can pay here: https://quickpay.example/kari\n\nPlease do not call, the old number is dead.\n\nKari",
        ..EMPTY
    },
    Letter {
        talk: "payment", from: ("Fjell & Co", "orders@fje11co.example"), to: &[BOB], subject: "Your payment did not go through",
        at: (1, 4, 26), is_new: true, html: Some(PAYMENT), ..EMPTY
    },
    Letter {
        talk: "parcel", from: ("Posten", "no-reply@posten.example"), to: &[BOB], subject: "Your parcel is on its way", at: (0, 7, 48),
        is_new: true, html: Some(PARCEL), ..EMPTY
    },
    Letter {
        talk: "receipt", from: ("Fjell & Co", "orders@fjellco.example"), to: &[BOB], subject: "Receipt for your order 48213", at: (1, 17, 22),
        text: "Thank you for your order.\n\n| What | Price |\n|---|---|\n| Ski gloves, size 6 | 349 kr |\n| Ski gloves, size 9 | \
               349 kr |\n\nYou have 60 days to change your mind.",
        ..EMPTY
    },
    Letter {
        talk: "signin", from: ("Photo Prints", "security@photoprints.example"), to: &[BOB], subject: "New sign-in to your account",
        at: (2, 22, 41), text: "Someone signed in to your account on Windows from Oslo. If it was you, there is nothing to do.", ..EMPTY
    },
    Letter {
        talk: "train", from: ("The Railway", "tickets@railway.example"), to: &[BOB], subject: "Your train to Bergen", at: (3, 12, 0),
        text: "Your tickets are ready.\n\nFriday 29 January, train 61\nOslo S 08:25, Bergen 15:14\nCarriage 4, seats 31 to 34\n\n\
               Have a good trip!",
        ..EMPTY
    },
    Letter {
        talk: "library", from: ("Nordvang Library", "library@nordvang.example"), to: &[BOB], subject: "The library misses three books", at: (5, 9, 0),
        text: "These have to be back by 4 January:\n\n- The Moomins and the Great Flood\n- 1000 Things with Wheels\n- Bread, slowly", ..EMPTY
    },
    Letter {
        talk: "soups", from: ("The Slow Kitchen", "hello@slowkitchen.example"), to: &[BOB], subject: "Five soups for a dark week",
        at: (0, 6, 0), is_new: true, is_news: true, html: Some(SOUPS), ..EMPTY
    },
    Letter {
        talk: "slopes", from: ("Fjell & Co", "news@fjellco.example"), to: &[BOB], subject: "Everything for the slopes, 40% off",
        at: (1, 6, 0), is_new: true, is_news: true, html: Some(SLOPES), ..EMPTY
    },
    Letter {
        talk: "source", from: ("Source Weekly", "weekly@source.example"), to: &[BOB], subject: "This week in open source", at: (2, 7, 0),
        is_news: true,
        text: "Worth a look\n\n- A new release of Rust, with faster builds\n- A map of the sky that runs in the terminal\n\
               - Five small tools for people who like their files in order\n\nRead all of it at https://source.example/weekly",
        ..EMPTY
    },
    Letter {
        talk: "garden", from: ("Green Fingers", "post@greenfingers.example"), to: &[BOB], subject: "The garden in January", at: (4, 7, 30),
        is_news: true, text: "Apple trees like to be pruned while they sleep. Choose a dry day without hard frost.", ..EMPTY
    },
    Letter {
        talk: "prize", from: ("Winner Office", "claim@w1nner.example"), to: &[BOB], subject: "You have been selected!!!", at: (1, 3, 14),
        folder: "Junk", text: "Congratulations! Your prize waits. Send your bank details today.", ..EMPTY
    },
    Letter {
        talk: "roof", from: ("Tak & Bygg", "post@takogbygg.example"), to: &[BOB], subject: "Offer for the roof", at: (20, 10, 0),
        folder: "House", text: "Hi Bob,\n\nHere is our offer: 184,000 kr, with new battens and gutters. We could begin in May.\n\nJonas", ..EMPTY
    },
    Letter {
        talk: "window", from: ("Glassmester Vik", "vik@glass.example"), to: &[BOB], subject: "The window in the hall", at: (31, 13, 0),
        folder: "House", text: "The glass is here. I can come on a Tuesday.\n\nOla Vik", ..EMPTY
    },
    Letter {
        talk: "window", from: BOB, to: &[("Glassmester Vik", "vik@glass.example")], subject: "Re: The window in the hall", at: (1, 10, 5),
        folder: "Sent", text: "Hi Ola,\n\nTuesday 12 January suits us. Could you come before noon?\n\nBob", ..EMPTY
    },
    Letter {
        talk: "trailer", from: BOB, to: &[NILS], subject: "Can we borrow your trailer?", at: (3, 20, 10), folder: "Sent",
        text: "Hi Nils,\n\nCould we borrow your trailer on Saturday 9 January? We have an old sofa that has to go to the \
               recycling centre.\n\nBob",
        ..EMPTY
    },
];

/// What the newsletters sent in the weeks before, and whether anybody opened them.
#[rustfmt::skip]
const EARLIER_NEWS: &[(&str, (&str, &str), bool, &[&str])] = &[
    ("soups", ("The Slow Kitchen", "hello@slowkitchen.example"), true, &[
        "Seven biscuits, one dough", "What to do with a whole pumpkin", "Bread for people without time",
        "The best of the mushrooms", "Apples, apples, apples",
    ]),
    ("slopes", ("Fjell & Co", "news@fjellco.example"), false, &[
        "Last chance: jackets", "Only today: free shipping", "You forgot something", "New in: headlamps", "Black week begins",
        "Black week goes on", "Black week is almost over", "Wool for everyone", "We miss you",
    ]),
    ("source", ("Source Weekly", "weekly@source.example"), true, &["Small tools, big maps", "A database in one file", "Terminals again"]),
    ("garden", ("Green Fingers", "post@greenfingers.example"), false, &["Bulbs in the ground", "Leaves are not rubbish", "The last roses"]),
];

/// They have numbers from here on.
const EARLIER: usize = 1000;

const EMPTY: Letter = Letter {
    talk: "",
    from: ("", ""),
    to: &[],
    subject: "",
    at: (0, 0, 0),
    text: "",
    html: None,
    file: None,
    album: "",
    is_news: false,
    is_new: false,
    is_flagged: false,
    folder: "",
    invite: None,
};

/// What the service remembers.
pub const FILE: &str = "pretend-mail.json";

/// The service, with everything that was there when the test home ran the last time.
pub async fn open(data: &Path) -> anyhow::Result<PretendMail> {
    Ok(PretendMail::start_with(Skills::ALL, &data.join(FILE)).await?)
}

/// `samples` has the photos that the family took.
pub async fn fill(family: &Family, post: &PretendMail, samples: &Path) -> anyhow::Result<()> {
    for (_, address) in [BOB, ALICE] {
        post.add_mailbox(address, PASSWORD);
    }
    post.add_folder(BOB.1, "House", None);
    post.add_folder(BOB.1, "Archive", Some("\\Archive"));
    let now = ZonedDateTime::now();
    // The oldest first, as they would have come.
    let mut letters: Vec<_> = LETTERS.iter().map(|letter| (letter.came(&now), letter)).collect();
    letters.sort_by(|(one, _), (other, _)| one.cmp(other));
    for (index, (came, letter)) in letters.iter().enumerate() {
        let raw = letter.raw(index, came, samples)?;
        let mut flags = vec![];
        if !letter.is_new {
            flags.push("\\Seen");
        }
        if letter.is_flagged {
            flags.push("\\Flagged");
        }
        let folder = if letter.folder.is_empty() { "INBOX" } else { letter.folder };
        post.put(BOB.1, folder, &raw, &flags, came.timestamp()).context("there is no such folder")?;
    }
    for (talk, from, is_read, subjects) in EARLIER_NEWS {
        for (week, subject) in subjects.iter().enumerate() {
            let days = 9 + 7 * i64::try_from(week)?;
            let letter = Letter { talk, from: *from, to: &[BOB], subject, at: (days, 6, 0), is_news: true, ..EMPTY };
            let came = letter.came(&now);
            let raw =
                Letter { text: "There is more about it on our page.", ..letter }.raw(EARLIER + week, &came, samples)?;
            let flags: &[&str] = if *is_read { &["\\Seen"] } else { &[] };
            post.put(BOB.1, "Archive", &raw, flags, came.timestamp()).context("there is no archive")?;
        }
    }
    connect(&family.bob, BOB.1).await?;
    // The invitations take a moment, in which somebody could still stop them.
    let games = guests::invite(&family.bob).await?;
    connect(&family.alice, ALICE.1).await?;
    wait_for_sorting(&family.bob).await?;
    guests::answer(&games, BOB, post).await?;
    arrange(&family.bob, post, &now).await
}

/// What somebody has who uses mail every day: labels, rules, templates, and something that waits. Only in a new home:
/// these would also touch a real mailbox that somebody has added.
async fn arrange(bob: &Session, post: &PretendMail, now: &ZonedDateTime) -> anyhow::Result<()> {
    let all = bob.mail_threads(&FindThreads::default()).await?.threads;
    let about = |subject: &str| {
        let found = all.iter().find(|line| line.subject.ends_with(subject));
        found.map(|line| line.id).with_context(|| format!("there is no mail about “{subject}”"))
    };
    let mut labels = vec![];
    for name in ["Family", "School", "House", "Travel"] {
        labels.push(bob.add_mail_label(&NewLabel { name: name.into(), color: None }).await?.id);
    }
    let [family, school, house, travel] = labels[..] else { anyhow::bail!("there are four labels") };
    for (subject, label) in [
        ("Cabin at Easter?", family),
        ("Cabin at Easter?", travel),
        ("Bilder fra bursdagen", family),
        ("Offer for the roof", house),
        ("The window in the hall", house),
        ("Your train to Bergen", travel),
    ] {
        bob.change_mail(vec![about(subject)?], Change::Label { label, on: true }).await?;
    }
    let rules = [
        (
            Fits { from: vec!["@nordvang-school.example".into()], ..Fits::default() },
            vec![Change::Label { label: school, on: true }, Change::Flag(true)],
        ),
        (
            Fits { about: "Invoices and offers for the house".into(), ..Fits::default() },
            vec![Change::Label { label: house, on: true }],
        ),
        (
            Fits { from: vec!["orders@fjellco.example".into()], subject: vec!["receipt".into()], ..Fits::default() },
            vec![Change::Read(true), Change::Move(FolderRole::Archive)],
        ),
    ];
    for (fits, changes) in rules {
        let details = RuleDetails { mailbox: None, fits, changes, is_on: true };
        bob.add_mail_rule(&NewRule { details, also_old: true, task: None }).await?;
    }
    bob.add_mail_rule(&NewRule { details: RuleDetails::block("deals@w1nner.example"), also_old: false, task: None })
        .await?;

    for (name, subject, text) in [
        ("Thank you", "", "Thank you for your email. I will look at it this week and get back to you.\n\nBob"),
        (
            "Sick child",
            "Leo is at home today",
            "Hello,\n\nLeo has a fever and stays at home today. I will let you know when he is back.\n\nBest regards,\nBob Berg",
        ),
        (
            "Asking for an offer",
            "Could you send us an offer?",
            "Hello,\n\nwe are looking for someone who can help us with this:\n\n- \n\nCould you send us an offer, and say when you \
             could begin?\n\nBest regards,\nBob Berg",
        ),
    ] {
        let template = TemplateContent { name: name.into(), subject: subject.into(), text: text.into() };
        bob.add_mail_template(&template).await?;
    }

    let morning = |days: i64| {
        let day = now.date().saturating_add(Span::new().days(days));
        anyhow::Ok(day.to_datetime(time(8, 0, 0, 0)).to_zoned_datetime(now.time_zone().clone())?.timestamp())
    };
    bob.change_mail(vec![about("The library misses three books")?], Change::Snooze(Some(morning(3)?))).await?;
    let mailbox = bob.mailboxes().await?.into_iter().next().context("bob has a mailbox")?;
    let signature = "Bob Berg\nSkogveien 12, Oslo".into();
    bob.change_mailbox(mailbox.id, &MailboxDetails { signature, ..mailbox.details }).await?;
    let mailbox = mailbox.id;
    let person = |(name, address): (&str, &str)| Party::new(name, address);
    let drafts = [
        (
            ("Jonas Tak", "post@takogbygg.example"),
            "The roof",
            "Hi Jonas,\n\nthank you for the offer. **We would like to begin in May.** Two questions:\n\n\
             1. Are the gutters *included*?\n2. How long does it take?\n\nBob",
            Some(morning(1)?),
        ),
        (("Tove Nygård", "tove@skogveien.example"), "Snow in week 3", "Hi Tove,\n\nwe can take", None),
    ];
    for (to, subject, text, at) in drafts {
        let draft = bob.begin_mail(&NewDraft { mailbox: Some(mailbox), begins: None }).await?;
        let (to, subject, text) = (vec![person(to)], subject.into(), text.into());
        let content = DraftContent { to, subject, text, ..DraftContent::new(mailbox) };
        bob.change_mail_draft(draft.id, &content).await?;
        if at.is_some() {
            bob.send_mail(draft.id, &SendDraft { at, ..SendDraft::default() }).await?;
        }
    }
    // This one was begun on a phone.
    let raw = format!(
        "From: Bob Berg <{}>\nTo: Kari Holm <kari@holm.example>\nSubject: Shopping list for the cabin\n\
         Date: {}\nMessage-ID: <cabin@phone.example>\nMIME-Version: 1.0\nContent-Type: text/html; charset=utf-8\n\n\
         <div>Hi Kari,</div><div><br></div><div>we bring <b style=\"color: #b3261e\">the big pot</b> and:</div>\
         <ul><li>Oranges</li><li>Cocoa</li><li><span style=\"background: #ffe082\">Candles</span></li></ul>\n",
        BOB.1,
        now.strftime("%a, %d %b %Y %H:%M:%S %z"),
    );
    post.put(BOB.1, "Drafts", &raw, &["\\Draft", "\\Seen"], now.timestamp()).context("there are no drafts")?;
    Ok(())
}

async fn connect(person: &Session, address: &str) -> anyhow::Result<()> {
    person.add_mailbox(&NewAccount::mailbox(address, PASSWORD)).await?;
    Ok(())
}

/// Until all of it is here, and the pretend AI has looked at the inbox.
async fn wait_for_sorting(person: &Session) -> anyhow::Result<()> {
    for _ in 0..150 {
        let is_here = person.mailboxes().await?.iter().all(|mailbox| mailbox.state == MailboxState::Current);
        let find = FindThreads { place: Place::Inbox(None), ..Default::default() };
        let found = person.mail_threads(&find).await?.threads;
        // What nobody has answered is there as well, but it is not new mail that the AI sorts.
        let is_sorted = |line: &ThreadLine| line.gist.is_some() || line.reminder.is_some();
        if is_here && found.len() > 12 && found.iter().all(is_sorted) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    anyhow::bail!("the pretend AI did not sort the mail")
}

impl Letter {
    fn came(&self, now: &ZonedDateTime) -> ZonedDateTime {
        let (days, hour, minute) = self.at;
        let day = now.date().saturating_sub(Span::new().days(days));
        let then = day.to_datetime(time(hour, minute, 0, 0)).to_zoned_datetime(now.time_zone().clone());
        // Early in the morning, some of it would still have to come.
        match then {
            Ok(then) if then < *now => then,
            _ => now.saturating_sub(i64::from(hour).minutes()),
        }
    }

    fn raw(&self, index: usize, came: &ZonedDateTime, samples: &Path) -> anyhow::Result<String> {
        let id = |index: usize| format!("{}-{index}@bergs.example", self.talk);
        let is_first = !self.subject.starts_with("Re: ");
        // An earlier newsletter does not belong to a conversation.
        let is_alone = index >= EARLIER;
        let own = if is_first && !is_alone { format!("{}@bergs.example", self.talk) } else { id(index) };
        let mut mail = MessageBuilder::new()
            .from(self.from)
            .to(self.to.to_vec())
            .subject(self.subject)
            .message_id(own)
            .header("Date", Raw::new(came.strftime("%a, %d %b %Y %H:%M:%S %z").to_string()));
        if !is_first {
            mail = mail.header("References", MessageId::new(format!("{}@bergs.example", self.talk)));
        }
        if self.is_news {
            // Most can be told with a mail, and some only on their page.
            let how = match self.talk {
                "source" => format!("<https://{}.example/stop>", self.talk),
                talk => format!("<mailto:stop@{talk}.example>"),
            };
            mail = mail.header("List-Unsubscribe", Raw::new(how));
        }
        if let Some(invite) = &self.invite {
            let file = invite.file(self, came)?.replace('\n', "\r\n");
            let both =
                vec![MimePart::new("text/plain", self.text), MimePart::new("text/calendar; method=REQUEST", file)];
            mail = mail.body(MimePart::new("multipart/alternative", both));
        } else if !self.text.is_empty() {
            mail = mail.text_body(self.text);
        }
        if let Some(html) = self.html {
            mail = mail.html_body(html);
            for (name, mime, content) in PICTURES.iter().filter(|(name, ..)| html.contains(name)) {
                mail = mail.inline(*mime, *name, *content);
            }
        }
        if let Some((name, mime, content)) = self.file {
            mail = mail.attachment(mime, name, content);
        }
        for (name, photo) in photos::of(self.album, samples).into_iter().take(3) {
            mail = mail.attachment("image/jpeg", name, fs::read(photo)?);
        }
        let (_, site) = self.from.1.split_once('@').context("no address")?;
        // The service of the mailbox says so for all of them. Even one that pretends to be somebody has a name of its own.
        let proof = format!("Authentication-Results: mx.bergs.example; dmarc=pass header.from={site}\r\n");
        Ok(proof + &mail.write_to_string()?)
    }
}

impl Invite {
    fn file(&self, letter: &Letter, came: &ZonedDateTime) -> anyhow::Result<String> {
        let (days, from, until) = self.at;
        let day = ZonedDateTime::now().date().saturating_add(Span::new().days(days));
        let at = |hour| {
            let at = day.at(hour, 0, 0, 0).to_zoned_datetime(came.time_zone().clone())?;
            anyhow::Ok(at.timestamp().strftime("%Y%m%dT%H%M%SZ").to_string())
        };
        let guest = |((name, address), said): ((&str, &str), &str)| {
            format!("ATTENDEE;CN={name};PARTSTAT={said};RSVP=TRUE:mailto:{address}\n")
        };
        let guests: String =
            [(BOB, "NEEDS-ACTION")].into_iter().chain(self.guests.iter().copied()).map(guest).collect();
        let (name, address) = letter.from;
        let link = if self.link.is_empty() { String::new() } else { format!("X-GOOGLE-CONFERENCE:{}\n", self.link) };
        Ok(format!(
            "BEGIN:VCALENDAR\nVERSION:2.0\nPRODID:-//Bergs//EN\nMETHOD:REQUEST\nBEGIN:VEVENT\nUID:{}@bergs.example\n\
             DTSTAMP:{}\nDTSTART:{}\nDTEND:{}\nSEQUENCE:0\nSUMMARY:{}\nLOCATION:{}\n{link}\
             ORGANIZER;CN={name}:mailto:{address}\n{guests}END:VEVENT\nEND:VCALENDAR\n",
            letter.talk,
            came.timestamp().strftime("%Y%m%dT%H%M%SZ"),
            at(from)?,
            at(until)?,
            self.title,
            self.place,
        ))
    }
}

/// What the pretend AI writes down about the mails in a question.
pub fn sorted(question: &str) -> Value {
    let mails = question.split("<mail number=\"").skip(1).map(|part| {
        let number: usize = part.split('"').next().and_then(|number| number.parse().ok()).unwrap_or_default();
        let known = THOUGHTS.iter().find(|(subject, ..)| {
            let subject = subject.to_lowercase();
            part.contains(&format!("subject: {subject}\n")) || part.contains(&format!("subject: re: {subject}\n"))
        });
        // The only rule in plain words is about the house.
        let is_about_house =
            part.contains(" check=") && ["electricity", "the roof"].iter().any(|word| part.contains(word));
        let rules: &[usize] = if is_about_house { &[1] } else { &[] };
        let why = |subject: &str, kind: &str, to_answer: bool| match kind {
            _ if SCAMS.contains(&subject) => "Asks for money or card details, and the sender isn't who they say",
            _ if to_answer => "Asks you something and waits for your answer",
            _ if TO_DO.contains(&subject) => "There's something you have to do",
            "updates" => "About something you ordered or signed up for",
            "news" => "Sent to a mailing list",
            _ => "Written to you by a person",
        };
        match known {
            Some((subject, kind, gist, to_answer, to_remember)) => json!({
                "number": number, "kind": kind, "gist": gist, "to_answer": to_answer, "to_remember": to_remember,
                "to_do": TO_DO.contains(subject), "scam": SCAMS.contains(subject), "rules": rules,
                "why": why(subject, kind, *to_answer),
            }),
            None => json!({
                "number": number, "kind": "for_you", "gist": "Something the pretend AI does not know",
                "to_answer": part.contains('?'), "to_remember": false, "to_do": false, "scam": false, "rules": rules,
                "why": "The pretend AI doesn't know this email",
            }),
        }
    });
    json!({ "mails": mails.collect::<Vec<_>>() })
}

/// Which of the sent mails in a question wait for an answer. One of them has waited long enough.
pub fn checked(question: &str) -> Value {
    let waits = [
        ("subject: can we borrow your trailer?", "You asked to borrow the trailer on 9 January", "2020-01-01"),
        ("subject: re: the window in the hall", "You asked whether Tuesday morning works", ""),
    ];
    let mails = question.split("<mail number=\"").skip(1).map(|part| {
        let number: usize = part.split('"').next().and_then(|number| number.parse().ok()).unwrap_or_default();
        let found = waits.iter().find(|(subject, ..)| part.contains(subject));
        let (what, day) = found.map_or(("", ""), |(_, what, day)| (*what, *day));
        json!({ "number": number, "waits": found.is_some(), "what": what, "remind_on": day })
    });
    json!({ "mails": mails.collect::<Vec<_>>() })
}

/// What the pretend AI notes about one conversation that it has read as a whole.
pub fn noted(question: &str) -> Value {
    let today = question.split_once("now: ").and_then(|(_, rest)| rest.split([' ', ',']).nth(2)?.parse::<Date>().ok());
    let today = today.unwrap_or_else(|| ZonedDateTime::now().date());
    // The letters only say the day and the month.
    let next = |month, day| {
        let this_year = date(today.year(), month, day);
        if this_year < today { date(today.year() + 1, month, day) } else { this_year }
    };
    let sunday = today.nth_weekday(1, Weekday::Sunday).unwrap_or(today);
    let is_about = |subject: &str| question.contains(&format!("the conversation \"{subject}"));
    let nothing = json!({ "points": [], "to_do": "", "due": "", "replies": [] });
    match () {
        () if is_about("parents' evening") => {
            let evening = next(1, 21);
            let replies = [(17, 40), (18, 20), (19, 10)].map(|(hour, minute)| {
                let (start, end) = (evening.at(hour, minute, 0, 0), evening.at(hour, minute + 10, 0, 0));
                let said = format!("{hour}:{minute}");
                json!({
                    "label": said, "says": format!("Take the time at {said} and say thank you"),
                    "event": {
                        "title": "Parents' evening, class 3B", "place": "Nordvang School, room 12",
                        "start": start.strftime("%Y-%m-%dT%H:%M").to_string(),
                        "end": end.strftime("%Y-%m-%dT%H:%M").to_string(),
                    },
                })
            });
            json!({
                "points": [], "to_do": "Pick a time for the parents' evening", "due": next(1, 12), "replies": replies,
            })
        }
        () if is_about("cabin at easter") => {
            let points = [
                "The cabin is free from 24 March, and you want to come on Thursday",
                "Kari asks if you bring the sledges, and if Emma still doesn't eat fish",
                "The neighbour with the snow plough has to know by Sunday",
            ];
            let stay = json!({ "title": "Cabin with Kari and Nils", "start": next(3, 25), "end": next(3, 29) });
            json!({
                "points": if question.contains("asks for the points") { json!(points) } else { json!([]) },
                "to_do": "Tell Kari if you're coming to the cabin", "due": sunday,
                "replies": [
                    {
                        "label": "Yes, from Thursday", "says": "Say yes, they come on Thursday and bring the sledges",
                        "event": stay,
                    },
                    { "label": "Not this year", "says": "Say that they can't come this year, and thank Kari" },
                ],
            })
        }
        () if is_about("the boat") => json!({
            "points": [], "to_do": "Tell Erik whether to sell the boat", "due": "",
            "replies": [
                { "label": "Yes, sell it", "says": "Accept the 38,000 kr and thank Erik for his help" },
                { "label": "Ask for more", "says": "Ask Erik to try for 42,000 kr first" },
                { "label": "No, keep it", "says": "Say that the boat stays after all" },
            ],
        }),
        () if is_about("your electricity invoice") => json!({
            "points": [], "to_do": "Pay 1,284 kr to Nordlys Energy", "due": next(1, 14), "replies": [],
        }),
        () if is_about("minutes from the street") => json!({
            "points": [], "to_do": "Clear the snow in week 3", "due": "", "replies": [],
        }),
        () => nothing,
    }
}

/// Looks for what Erik wants, writes to him and sends it. `last` is what the last tool said.
pub fn tell_erik(last: Option<String>, turn: usize) -> Say {
    let last = last.unwrap_or_default();
    let after = |words: &str| {
        let rest = last.split_once(words)?.1;
        Some(rest.split([',', ' ', '\n']).next()?.trim_end_matches('.').to_owned())
    };
    match turn {
        0 => Say {
            thinking: "I should read what Erik wrote about the boat first.",
            calls: vec![("search", json!({ "query": "boat", "kinds": ["mail"] }))],
            ..Say::default()
        },
        1 => {
            let text = "Hi Erik,\n\nYes, please say yes. 38,000 is a fair price, and next week suits me well.\n\n\
                        Thank you for taking care of it!\n\nBob";
            let mail = json!({ "to": [ERIK.1], "subject": "The boat", "text": text });
            Say { calls: vec![("write_mail", mail)], ..Say::default() }
        }
        2 => match (after("Draft "), after(", version ")) {
            (Some(draft), Some(version)) => {
                Say { calls: vec![("send_mail", json!({ "draft": draft, "version": version }))], ..Say::default() }
            }
            _ => Say {
                text: "I can't write emails for you yet. To change that, go to Mail, open your mailbox and turn on \
                       “Assistant access”.",
                ..Say::default()
            },
        },
        _ if last.contains("will be sent") => {
            Say { text: "I told Erik that you accept the 38,000 kr.", ..Say::default() }
        }
        _ => Say { text: "The email to Erik is in your drafts. I haven't sent it.", ..Say::default() },
    }
}

/// The mail that the pretend AI writes.
pub fn written(question: &str) -> Value {
    let to = question.split("the mail goes to: ").nth(1).and_then(|rest| rest.lines().next()).unwrap_or_default();
    let name = to.split([' ', '<', '@']).next().unwrap_or_default();
    let mut letters = name.chars();
    let name: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
    // Nobody is called Nordvang.
    let name = if to.contains("school") { "Hanne".into() } else { name };
    let wish = question.split("what the person wants: ").nth(1).unwrap_or_default();
    let is = |word: &str| wish.contains(word);
    let body = match () {
        () if is("suggest one or two other times") => {
            "Sadly I'm not free at that time. Would the same day at 19:00 suit you, or Sunday at 11:00?"
        }
        () if is("follow-up") => {
            "Did you see my last email? It would be good to know what you think, so that we can plan."
        }
        () if is("no, sorry") => "Thank you for asking. Sadly it does not work out this time, but please ask me again.",
        () if is("come back to this") => {
            "Thank you for your mail. I have to look into it first and will come back to you in a few days."
        }
        () if is("can't come this year") => {
            "Thank you for asking us! Sadly it does not work out this year, but we would love to come another time."
        }
        () if is("42,000") => {
            "Thank you for finding somebody! Could you ask her for 42,000 first? If she says no, we can talk again."
        }
        () if is("boat stays") => {
            "Thank you for asking around. We have thought about it, and the boat stays after all."
        }
        () if question.contains("sledges") => {
            "Thursday it is! We will bring both sledges, and the helmets.\n\nEmma still does not eat fish, but she is happy \
             with anything that has cheese on it.\n\nWe are looking forward to it."
        }
        () if question.contains("horten") => {
            "Yes, please say yes. 38,000 is a fair price, and next week suits me well.\n\nThank you for taking care of it!"
        }
        () if question.contains("parents' evening") => {
            let time = ["17:40", "19:10"].into_iter().find(|time| is(time)).unwrap_or("18:20");
            &format!("Thank you for the invitation. We would like to come at {time}, if it is still free.")
        }
        () => "Thank you for your mail. Yes, gladly!",
    };
    json!({ "subject": "A few words", "text": format!("Hi {name},\n\n{body}\n\nBob") })
}
