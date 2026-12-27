//! Who can see what people keep here: what each sign means, what the owner of the hub could see, and what happens once
//! something is not shared any more. Only what is true belongs here, and `hub-server/tests/privacy.rs` tries it.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{Account, AiSeesRows, Loaded, Part, Section, Seen, audiences, seen_by, seen_by_means, seen_by_picture};
use hub_client::protocol::{Audience, PersonSummary, Role, ai::AiSees};
use hub_ui::{ActiveStyle, Card, Icon, StyledText, page, row, section};

const OWNER: &str = "What the owner can see";
const OTHERS: &str = "Who else can get access";
/// It has the same title in the app for photos.
const PHOTOS: &str = "Let AI look at photos";
const UPLOADS: &str = "Let AI organize uploads";
const STOPS: &str = "When you stop sharing";

pub const PRIVACY: Section = Section::new("privacy", "Privacy", Icon::Lock, |_, cx| cx.new(Privacy::new).into())
    .seen(Seen::Each)
    .setting()
    .also("who sees my things, private, sharing, secret, hide from others, personvern")
    .about("Who can see what you save, what the owner of the hub can see, and what happens when you stop sharing")
    .parts(&[
        Part::of("Visible to", Icon::Lock),
        Part::of(OWNER, Icon::Eye),
        Part::of(OTHERS, Icon::Key),
        Part::of(PHOTOS, Icon::Photos),
        Part::of(UPLOADS, Icon::Upload),
        Part::of(STOPS, Icon::Undo),
    ]);

struct Privacy {
    people: Loaded<Vec<PersonSummary>>,
    /// What the AI looks at without being asked.
    photos: Entity<AiSeesRows>,
    uploads: Entity<AiSeesRows>,
}

/// How much somebody can see.
#[derive(Clone, Copy)]
enum Sees {
    Nothing,
    /// Only somebody who does more than use the app.
    WithAccess(&'static str),
    Everything,
}

/// One answer: what it is about, how much of it somebody sees, and the exact words.
struct Line(Icon, &'static str, Sees, SharedString);

impl Privacy {
    fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["people", "accounts", "circles"],
            |this: &mut Self| &mut this.people,
            |session| async move { session.people().await },
        );
        let [photos, uploads] = [AiSees::Photos, AiSees::Uploads].map(|what| {
            let rows = cx.new(|cx| AiSeesRows::new(what, cx));
            cx.observe(&rows, |_, _, cx| cx.notify()).detach();
            rows
        });
        Self { people: Loaded::Loading, photos, uploads }
    }

    /// Everybody who can be chosen right now, with the sign that they have everywhere in the app.
    fn signs(&self, cx: &App) -> Card {
        let mut all = audiences(cx);
        // From the fewest to the most.
        all.sort_by_key(|audience| match audience {
            Audience::Private => 0,
            Audience::Circle(_) => 1,
            Audience::Home => 2,
        });
        let c = cx.style().colors.clone();
        let rows = all.into_iter().enumerate().map(|(at, audience)| {
            let sign = div().text_color(c.text_secondary).child(seen_by_picture(audience, px(22.), cx));
            row(sign, seen_by(audience, cx), seen_by_means(audience, cx), vec![], at == 0, cx)
        });
        Card::new().flush().children(rows.collect::<Vec<_>>())
    }

    fn owner(&self, cx: &App) -> Div {
        let is_owner = cx.global::<Account>().me.role == Role::Owner;
        let name = match &self.people {
            Loaded::Ready(people) => people
                .iter()
                .find(|one| one.account.as_ref().is_some_and(|account| account.role == Role::Owner))
                .map(|one| one.person.name.clone()),
            _ => None,
        };
        let words = match name {
            _ if is_owner => "You're the owner of this hub. This is what you can see of the others here.".to_owned(),
            Some(name) => format!("{name} is the owner of this hub. The same goes for administrators."),
            None => "The same goes for administrators.".to_owned(),
        };
        let computer = Sees::WithAccess("With access to the hub's computer");
        let lines = vec![
            Line(
                Icon::Lock,
                "Private things and other people's groups",
                Sees::Nothing,
                "The app doesn't show them, and neither do the owner's assistant, search and connected apps.".into(),
            ),
            Line(
                Icon::Comment,
                "Messages and calls",
                Sees::Nothing,
                "End-to-end encrypted between the members' devices. The hub only knows who is in a chat and when someone \
                 writes. If the assistant is a member, the hub can read the chat too."
                    .into(),
            ),
            Line(
                Icon::Server,
                "Everything else on the hub's computer",
                computer,
                "Someone who can sign in to that computer as an administrator could open your files and read your \
                 calendars, contacts, mail and chats with the assistant. They could also reset your password, which \
                 signs you out everywhere."
                    .into(),
            ),
            Line(
                Icon::Disk,
                "Backups",
                Sees::WithAccess("With the recovery key"),
                "Encrypted. Anyone with a backup and the recovery key can open everything in it except messages. Only \
                 the owner can see the key."
                    .into(),
            ),
            Line(
                Icon::Person,
                "Account details",
                Sees::Everything,
                "Name, picture, username and role, and what each person's use of the shared AI models costs.".into(),
            ),
        ];
        part(OWNER, words, answers(lines, cx), cx)
    }

    fn others(&self, cx: &App) -> Div {
        let lines = [
            (
                Icon::Key,
                "Emergency contacts",
                "Someone you add as an emergency contact can request access. If you don't deny it during the waiting \
                 time, they can export your private data.",
            ),
            (
                Icon::Person,
                "A child's parents",
                "Whoever manages a child's account can see where the child is signed in and reset the password.",
            ),
            (
                Icon::Named("plug"),
                "Connected apps",
                "An app you connect can read what you allow, until you disconnect it.",
            ),
        ];
        part(OTHERS, "People and apps besides the owner.", facts(lines, cx), cx)
    }

    fn stops(&self, cx: &App) -> Div {
        let lines = [
            (
                Icon::People,
                "People at home",
                "They lose access right away: in the app, in search and for their assistant. Copies they saved stay \
                 with them. What their assistant already used stays in their chats, and in their own Activity for 30 \
                 days.",
            ),
            (
                Icon::Named("homes"),
                "Other homes",
                "The other home loses access right away. Copies that people there saved stay with them.",
            ),
            (
                Icon::Assistant,
                "AI providers",
                "What the assistant already sent to a provider stays there for as long as its terms say. Models that \
                 run at home send nothing.",
            ),
        ];
        part(STOPS, "What happens to something when you make it private again.", facts(lines, cx), cx)
    }
}

fn facts<const N: usize>(all: [(Icon, &'static str, &'static str); N], cx: &App) -> Card {
    let c = cx.style().colors.clone();
    let rows = all.into_iter().enumerate().map(|(at, (icon, title, words))| {
        row(icon.size(px(22.)).text_color(c.text_secondary), title, words, vec![], at == 0, cx)
    });
    Card::new().flush().children(rows.collect::<Vec<_>>())
}

fn answers(all: Vec<Line>, cx: &App) -> Card {
    let style = cx.style();
    let c = &style.colors;
    let rows = all.into_iter().enumerate().map(|(at, Line(icon, title, sees, words))| {
        let (sign, says, color) = match sees {
            Sees::Nothing => (Icon::Lock, "Can't see", c.added),
            Sees::WithAccess(how) => (Icon::Key, how, c.waiting_text),
            Sees::Everything => (Icon::Eye, "Can see", c.text_secondary),
        };
        let says = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_caption(&style)
            .text_color(color)
            .child(sign.size(px(13.)).flex_none())
            .child(says);
        let front = icon.size(px(22.)).text_color(c.text_secondary);
        row(front, title, words, vec![says.into_any_element()], at == 0, cx)
    });
    Card::new().flush().children(rows.collect::<Vec<_>>())
}

fn part(title: &'static str, words: impl Into<SharedString>, body: impl IntoElement, cx: &App) -> Div {
    section(title, words, cx).child(body)
}

impl Render for Privacy {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let signs = part(
            "Visible to",
            "Everything you save shows one of these. Click it to see where it's stored, or to change who can see it.",
            self.signs(cx),
            cx,
        );
        // Nothing without an AI.
        let part_of =
            |title, rows: &Entity<AiSeesRows>| rows.read(cx).about().map(|about| part(title, about, rows.clone(), cx));
        let ai = part_of(PHOTOS, &self.photos).into_iter().chain(part_of(UPLOADS, &self.uploads)).collect::<Vec<_>>();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .children([signs, self.owner(cx), self.others(cx)])
            .children(ai)
            .child(self.stops(cx));
        page("privacy", "Privacy", "Who can see what you save.", body, cx)
    }
}
