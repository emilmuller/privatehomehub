//! What the AI makes for people to look at and use: screens, for whatever a home wants to keep track of, and the smaller
//! pieces that it puts into its answers.
//!
//! The hub runs the program of a screen and sends what is to be seen as [`Part`]s. The app draws them with its own
//! controls and tells the hub what somebody did. So a new screen is in every app the moment it is made, and looks at
//! home in each of them.

use std::collections::BTreeMap;

use jiff::civil::{Date, Time};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{
    Audience, HomeOf,
    design::Node,
    house::DeviceKind,
    notices::{Thing, Weight},
};

/// A screen as it appears in the list of places to go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub id: Uuid,
    pub name: String,
    /// The name of an icon in `hub-icons`, such as `basket`.
    pub icon: String,
    /// What it is for, in one sentence.
    pub about: String,
    pub audience: Audience,
    /// Those with the same name that other people see, such as a group or only this person. All of them are one place in
    /// the app, where people switch between them.
    #[serde(default)]
    pub others: Vec<Twin>,
    /// The one of them that also shows what the others have, so this is where people begin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub everything: Option<Everything>,
    /// Whether it is a page of its own. Some only add to other pages, or work in the background.
    #[serde(default = "yes")]
    pub page: bool,
    /// Set if it is an element that other programs show, with the tag that they use for it, such as `boarding-pass`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    /// What it adds to other pages.
    #[serde(default)]
    pub adds: Vec<Addition>,
    /// The page of the apps that it stands in for.
    #[serde(default)]
    pub replaces: Option<String>,
    /// Set if another home shares it. Its program and what it shows stay there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<HomeOf>,
}

impl Screen {
    /// All that share this place, this one first.
    pub fn all(&self) -> impl Iterator<Item = Twin> {
        std::iter::once(Twin { id: self.id, audience: self.audience }).chain(self.others.iter().copied())
    }

    /// Whether it is one of those that share this place.
    pub fn has(&self, id: Uuid) -> bool {
        self.all().any(|one| one.id == id)
    }

    /// The one that only this person sees, if it shares the place with others.
    pub fn mine(&self) -> Option<Uuid> {
        self.others.iter().find(|other| other.audience == Audience::Private).map(|own| own.id)
    }
}

/// One of the screens that share a place in the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Twin {
    pub id: Uuid,
    pub audience: Audience,
}

/// A private screen that shows what all those with its name have, such as everything that somebody has to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Everything {
    pub id: Uuid,
    /// What it is called next to the others, such as "My tasks".
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Addition {
    /// The page, or the place in it, see [`crate::customize::SPOTS`].
    pub spot: String,
    /// The program that does it, for [`Touch::on`]. That can be what only this person has.
    pub from: Uuid,
}

fn yes() -> bool {
    true
}

/// What a program adds something to, when it is shown inside of a page of the apps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    /// The page, or the place in it, such as `calendar.event`.
    pub spot: String,
    /// The thing it is about. Nothing for a whole page.
    #[serde(default)]
    pub id: Option<Uuid>,
    /// Which one of those that repeat.
    #[serde(default)]
    pub day: Option<Date>,
}

/// What somebody does with a screen, or nothing at all to see it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Touch {
    /// What the screen remembers while somebody looks at it, such as the tab they are on.
    pub state: Map<String, Value>,
    /// They come back to it, so it is shown the way that they left it. What that was is in [`Look::state`]. Only an answer of
    /// the assistant knows it, and everything else begins with `state`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub resumes: bool,
    /// They have just picked or set what is in `state`, so an answer of the assistant keeps it for the next time.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub picks: bool,
    pub act: Option<Doing>,
    /// Shows what it adds there instead of its own page.
    pub on: Option<Subject>,
    /// Shows this [`Widget`] of it instead of its own page. A hub that doesn't know this shows the page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget: Option<String>,
    /// Where this device is, such as `Europe/Copenhagen`.
    pub time_zone: Option<String>,
    /// From now on this version of an element may share what the screen hands it, without asking again. See [`Shares`].
    pub always: Option<Uuid>,
    /// Only remembers this. The answer shows nothing.
    pub keep: Option<Keep>,
    /// The answer to [`Look::asks`], with the same act once more. Only for the own hub.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agreed: Option<Agreed>,
}

/// Somebody said yes to a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agreed {
    /// The [`Question::mark`] that they saw.
    pub mark: String,
    /// They do not want to be asked again.
    #[serde(default)]
    pub always: bool,
}

/// What somebody has to say yes to before a program does something with the app itself, such as sending an email. Whatever
/// the program says about it, the hub writes what would happen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// Another one as soon as anything in it is different, so that nobody says yes to something else.
    pub mark: String,
    /// The question, such as “Send this email?”.
    pub title: String,
    /// What would happen, a line for each thing.
    pub what: String,
    /// What is on the button for it, such as “Send”.
    pub yes: String,
    /// Whether they can say that they do not want to be asked again.
    #[serde(default)]
    pub can_always: bool,
}

/// The action that is there without a program defining it: it does what the assistant or the app can do. What that is stands
/// in [`Act::Run`] as `name`, `input` and `title`.
pub const USE: &str = "hub.use";

impl Touch {
    /// Whether nothing changes by it, so that an answer from earlier will do if the hub can't be reached.
    pub fn only_looks(&self) -> bool {
        self.act.is_none() && self.keep.is_none()
    }
}

/// Something that a program on the device wants to find again the next time, see [`OnDevice::kept`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keep {
    /// Its [`OnDevice::id`].
    pub program: String,
    /// JSON.
    pub value: String,
}

/// Runs one of the screen's own actions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Doing {
    pub action: String,
    /// What the screen said to pass on.
    #[serde(default)]
    pub with: Map<String, Value>,
    /// What was typed or chosen, by the name of the field.
    #[serde(default)]
    pub values: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<OfElement>,
    /// Not in the screen that somebody looks at, but in the one with the same name that these people have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Audience>,
}

/// A saved element inside of a screen, for what it brought itself and the screen knows nothing of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfElement {
    /// The element, see [`Screen::element`].
    pub id: Uuid,
    /// Which one, because it can be there several times. Everything that it remembers has a name that begins with this.
    pub copy: String,
}

/// What a screen looks like right now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub parts: Vec<Part>,
    pub state: Map<String, Value>,
    /// What an action has to say, for a moment.
    pub say: Option<String>,
    /// The versions of elements that nobody wants to be asked about any more, see [`Shares`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub may_share: Vec<Uuid>,
    /// Nothing has happened yet, because somebody has to say yes first. Then the rest of this is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asks: Option<Question>,
}

/// What somebody has to agree to first, because an element saves what it was handed where more people can see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shares {
    /// The version of the element.
    pub element: Uuid,
    /// The question, such as “Share this with everyone at home?”.
    pub title: String,
    /// Who would see what.
    pub what: String,
    /// What is on the button for it, such as “Share”.
    pub yes: String,
}

/// The one thing worth knowing without opening the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glance {
    #[serde(deserialize_with = "words")]
    pub big: String,
    #[serde(deserialize_with = "words")]
    pub small: String,
}

/// A widget for the desktop that a screen brings, such as one for each of its lists. [`Touch::widget`] shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub screen: Uuid,
    /// Which one of that screen. Empty if it has only one.
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// The name of an icon, like that of a screen.
    pub icon: String,
    /// What it is for, in a sentence or two.
    #[serde(default)]
    pub about: String,
    /// Who else can see what is on it.
    pub audience: Audience,
    /// What the screen remembers from the start when somebody opens it from there, such as which list they want to see.
    #[serde(default)]
    pub open: Map<String, Value>,
}

/// What happens when somebody presses something.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    Run {
        action: String,
        #[serde(default)]
        with: Map<String, Value>,
        /// Asks first, with this question.
        #[serde(default)]
        confirm: Option<String>,
        /// Not an action of the screen, but of an element in it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        of: Option<OfElement>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shares: Option<Shares>,
        /// See [`Doing::at`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Audience>,
    },
    /// Changes what the screen remembers and shows it again.
    Set {
        to: Map<String, Value>,
        /// What it no longer remembers.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        forget: Vec<String>,
    },
    /// Opens a form in front of the screen.
    Form(Box<Form>),
    /// Asks the AI: in a new conversation, or in the one it is part of. What was typed into a form is added.
    Ask(String),
    /// Opens another screen by its name.
    Screen(String),
    /// Lets people choose who can see something that the screen shows, such as a list.
    Share { id: Uuid, name: String },
    /// Opens a page on the internet in the browser.
    Link(String),
    /// Opens something in the part of the app that it belongs to, such as an email.
    Open(Thing),
    /// Puts a text on the clipboard, for whatever else they use.
    Copy(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
    Gray,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    Small,
    #[default]
    Normal,
    Heading,
    /// For a number or a word that says it all.
    Big,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "part", rename_all = "snake_case")]
pub enum Part {
    Text {
        #[serde(deserialize_with = "words")]
        text: String,
        #[serde(default)]
        size: Size,
        #[serde(default)]
        color: Option<Color>,
    },
    Markdown {
        text: String,
    },
    /// Side by side.
    Row {
        parts: Vec<Part>,
    },
    /// Side by side, each at least this wide, in as many lines as it takes.
    Grid {
        parts: Vec<Part>,
        #[serde(default)]
        width: Option<f32>,
    },
    Card {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        color: Option<Color>,
        #[serde(default)]
        parts: Vec<Part>,
        #[serde(default)]
        press: Option<Act>,
    },
    List {
        items: Vec<Item>,
        #[serde(default)]
        title: Option<String>,
    },
    /// Lists side by side. What is in them can be dragged from one to another.
    Board {
        columns: Vec<Column>,
    },
    Table {
        columns: Vec<TableColumn>,
        rows: Vec<TableRow>,
    },
    Stat {
        label: String,
        #[serde(deserialize_with = "words")]
        value: String,
        #[serde(default)]
        note: Option<String>,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        color: Option<Color>,
    },
    /// How far something has come, from 0 to 1.
    Progress {
        value: f32,
        #[serde(default)]
        label: Option<String>,
        /// Words at the end, such as `3 of 8`.
        #[serde(default)]
        end: Option<String>,
        #[serde(default)]
        color: Option<Color>,
    },
    Chart {
        kind: ChartKind,
        labels: Vec<Label>,
        series: Vec<Series>,
        /// Such as `kr` or `°C`.
        #[serde(default)]
        unit: Option<String>,
    },
    Button(Button),
    Form(Form),
    /// Ways to look at the same thing. The choice is in the state under this name.
    Tabs {
        name: String,
        options: Vec<Choice>,
        #[serde(deserialize_with = "words")]
        value: String,
    },
    /// Finds things while somebody types. The text is in the state under this name.
    Search {
        name: String,
        #[serde(default)]
        placeholder: Option<String>,
        #[serde(default)]
        value: String,
    },
    /// A number that people set by sliding. It is in the state under this name, also while they slide, so everything that
    /// depends on it moves along.
    Slider {
        name: String,
        #[serde(default)]
        label: Option<String>,
        value: f64,
        least: f64,
        most: f64,
        #[serde(default)]
        step: Option<f64>,
        /// Such as `kr` or `minutes`.
        #[serde(default)]
        unit: Option<String>,
    },
    /// For when there is nothing to show yet.
    Empty {
        title: String,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        button: Option<Button>,
    },
    Divider,
    /// An event of the calendar as it is now. People open and change it like everywhere else.
    Event {
        id: Uuid,
        /// Which one, if it repeats. The next one when left out.
        #[serde(default)]
        day: Option<Date>,
    },
    /// What is on in the calendar between two days, both included.
    Agenda {
        from: Date,
        #[serde(default)]
        until: Option<Date>,
        /// Only these. All that the person sees when empty.
        #[serde(default)]
        calendars: Vec<Uuid>,
        /// Only what has this in its title or place.
        #[serde(default)]
        text: Option<String>,
    },
    /// Photos and videos from the family's collection: these, or whatever is found for some words.
    Photos {
        #[serde(default)]
        ids: Vec<Uuid>,
        #[serde(default)]
        search: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    /// Other files, in the same way.
    Files {
        #[serde(default)]
        ids: Vec<Uuid>,
        #[serde(default)]
        search: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    /// What is attached to a thing of the hub, with everything to add, open and remove it.
    Attachments {
        id: Uuid,
        #[serde(default)]
        title: Option<String>,
    },
    /// Devices in the house, with everything to use them: these, or all in a room, on a floor, of a kind or all of that.
    Devices {
        #[serde(default)]
        ids: Vec<Uuid>,
        #[serde(default)]
        room: Option<String>,
        /// Apps before 0.5.0 don't know it, and show those of all floors.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor: Option<String>,
        #[serde(default)]
        kind: Option<DeviceKind>,
        #[serde(default)]
        title: Option<String>,
    },
    /// Something that the house does by itself, as it is now: what it is for, what each rule is doing, and its code.
    Automation {
        id: Uuid,
        /// Whether the code is there from the start. Otherwise people unfold it.
        #[serde(default)]
        code: bool,
    },
    /// A picture made of lines and shapes, for what no other part can show.
    Drawing {
        svg: String,
        /// What is to be seen, for people who do not see it.
        #[serde(default)]
        about: String,
    },
    /// Something that the AI designed itself, see [`crate::design`].
    Design(Box<Node>),
    /// A program that runs on the device of whoever looks, such as a game.
    OnDevice(Box<OnDevice>),
    /// Made for a newer app than this one.
    #[serde(other)]
    Unknown,
}

/// A program of the AI that runs on the device of whoever looks, in a web page that reaches nothing else, see `hub-sealed`.
/// It gets `data`, and all it can do outside is one of `acts`. A device without a web engine shows a picture of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OnDevice {
    /// Which one in the screen, so that it goes on running when the screen is drawn again.
    pub id: String,
    /// HTML with all scripts and styles in it. Never show it in a page that is not sealed.
    pub page: String,
    /// What there is to see and do, for people who don't see it and for devices that can't run it.
    pub about: String,
    /// JSON. As a text, because nothing in it means anything to anybody but the program.
    pub data: String,
    /// JSON as well: what it asked to find again the last time that this person used it, on any device.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kept: String,
    pub acts: Vec<NamedAct>,
    /// Where the hub has the libraries that it imports, below `/libraries/`, by how they stand in the page.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub libraries: BTreeMap<String, String>,
    /// Photos and files that it may have, if whoever looks may see them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Uuid>,
    /// How wide it is for its height.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f32>,
    /// In points. Without this and a ratio, it is as tall as what is in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    /// Only begins once somebody says so, because it comes from another home.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waits: bool,
}

/// Asks the hub for a picture of a program, for a device that can't run it. Everything about it comes from the app, because
/// the hub only has the program that makes it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShowProgram {
    pub program: OnDevice,
    /// The room for it, in points. A program without a shape of its own is as tall as it needs.
    pub width: f32,
    pub height: f32,
    /// Pixels for each point.
    pub scale: f32,
    /// The colors of the app, as programs get them.
    pub theme: Value,
}

/// What a program can do under this name. What it says about it is in `values`, like what somebody types into a form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedAct {
    pub name: String,
    pub act: Act,
}

/// One thing in a list or on a board.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    #[serde(deserialize_with = "words")]
    pub title: String,
    #[serde(deserialize_with = "maybe_words")]
    pub text: Option<String>,
    pub icon: Option<String>,
    pub color: Option<Color>,
    /// Shows the portrait of whoever has this name.
    pub person: Option<String>,
    /// The same for several people.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<String>,
    /// Shows a box to tick.
    pub checked: Option<bool>,
    /// What ticking the box does.
    pub check: Option<Act>,
    /// What takes that back, for where the item is gone once it is ticked, such as on a widget.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uncheck: Option<Act>,
    /// Words at the end of the line, such as an amount or a time.
    #[serde(deserialize_with = "maybe_words")]
    pub end: Option<String>,
    pub tags: Vec<Tag>,
    /// The thing that it stands for. A paperclip says so if there is anything attached to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Uuid>,
    pub press: Option<Act>,
    /// Small ones at the end, which show up under the pointer.
    pub buttons: Vec<Button>,
    /// What is passed on when it is dropped on another column.
    pub drag: Option<Map<String, Value>>,
}

/// The part of the hub that fills calendars with what is on screens.
pub const FILLS: &str = "screen";

/// What a calendar is [filled by](crate::calendar::CalendarContent::Provided) if this screen does it.
pub fn fills(screen: Uuid) -> String {
    format!("{FILLS}:{screen}")
}

/// One thing of a screen that belongs to a day, for the calendar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dated {
    pub day: Date,
    /// None for the whole day.
    #[serde(default)]
    pub time: Option<Time>,
    /// How long it takes.
    #[serde(default)]
    pub minutes: Option<u32>,
    /// Reminds those it is for so many minutes before that time. 0 is at the time itself.
    #[serde(default)]
    pub remind: Option<u16>,
    /// What moving it to another day does, with the new `day` and `time` in `values`.
    #[serde(default, rename = "move")]
    pub to_move: Option<Act>,
    #[serde(flatten)]
    pub item: Item,
}

/// One thing that a screen points out to somebody in the overview of their day, such as a chore that is late.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Noticed {
    /// The same for as long as it is about the same.
    #[serde(deserialize_with = "words")]
    pub id: String,
    /// What sort of thing it is, such as `late`. People can say that they do not want to hear of a sort.
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub weight: Weight,
    #[serde(deserialize_with = "words")]
    pub title: String,
    #[serde(default, deserialize_with = "maybe_words")]
    pub text: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    /// Who it is about, by their name.
    #[serde(default)]
    pub person: Option<String>,
    #[serde(default)]
    pub day: Option<Date>,
    #[serde(default)]
    pub time: Option<Time>,
    /// Opens something else than the screen, if it is [`Act::Open`].
    #[serde(default)]
    pub press: Option<Act>,
    #[serde(default)]
    pub buttons: Vec<NoticeButton>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoticeButton {
    pub label: String,
    pub press: Act,
    /// The action that takes it back.
    #[serde(default)]
    pub undo: Option<Act>,
}

/// A word or two that stand out in a line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tag {
    #[serde(deserialize_with = "words")]
    pub text: String,
    /// It follows on the text, the way the clocks of whoever looks show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<Time>,
    #[serde(default)]
    pub color: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub press: Option<Act>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub title: String,
    #[serde(default)]
    pub color: Option<Color>,
    pub items: Vec<Item>,
    /// Runs when something is dropped here, with `drag` of the item in `values`.
    #[serde(default)]
    pub drop: Option<Act>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableColumn {
    pub title: String,
    /// For numbers, which line up on the right.
    #[serde(default)]
    pub number: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableRow {
    pub cells: Vec<Label>,
    #[serde(default)]
    pub press: Option<Act>,
}

/// Words, also when the program of the screen gave a number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Label(#[serde(deserialize_with = "words")] pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    Line,
    Bar,
    /// Parts of a whole. Takes one series.
    Donut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Series {
    #[serde(default)]
    pub name: String,
    /// One for every label. Empty where nothing is known.
    pub values: Vec<Option<f64>>,
    #[serde(default)]
    pub color: Option<Color>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub label: String,
    #[serde(default)]
    pub icon: Option<String>,
    /// The one thing most people come to do.
    #[serde(default)]
    pub primary: bool,
    /// For what cannot be undone.
    #[serde(default)]
    pub danger: bool,
    pub press: Act,
    /// The action that takes it back. The app offers it afterwards.
    #[serde(default)]
    pub undo: Option<Act>,
}

/// Fields with a button. What was typed goes to the action in `values`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Form {
    pub fields: Vec<Field>,
    #[serde(default)]
    pub title: Option<String>,
    /// The words on the button.
    #[serde(default)]
    pub button: Option<String>,
    /// [`Act::Run`], or [`Act::Ask`] to give the answers to the AI.
    pub done: Act,
    /// Has no button and is saved as soon as somebody changes something. For details of one thing.
    #[serde(default)]
    pub live: bool,
    /// The thing that it is about. What is attached to it is shown below the fields and saved with them. It can also be one
    /// that `done` makes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub kind: FieldKind,
    /// What is there at first.
    #[serde(default)]
    pub value: Value,
    /// For [`FieldKind::Choice`].
    #[serde(default)]
    pub options: Vec<Choice>,
    #[serde(default)]
    pub placeholder: Option<String>,
    /// Whether it may stay empty.
    #[serde(default)]
    pub optional: bool,
    /// For [`FieldKind::Text`]: the app reads when something is and who does it, such as "every Saturday, me and Alice take
    /// turns", takes that out of the text and puts it into the fields for that in the same form.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reads: bool,
    /// For [`FieldKind::Repeat`]: people can also choose that it counts from the day something was done.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after_done: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    #[default]
    Text,
    /// Several lines.
    Long,
    Number,
    /// Comes back as `2026-12-24`.
    Date,
    /// Comes back as `18:30`.
    Time,
    Choice,
    /// Yes or no.
    Switch,
    /// Any number of people. Comes back as a list of ids. The options say who there is to choose from.
    People,
    /// How something repeats, picked like in the calendar. It begins on the day in the date field of the same form. Comes
    /// back as a [`TaskRepeat`](crate::calendar::TaskRepeat).
    Repeat,
    /// How those in the field for people of the same form share it, which is only a question for several of them and for
    /// what repeats. Comes back as [`Turns`].
    Turns,
}

/// How several people share what repeats.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turns {
    /// One after the other. Whoever did it the longest ago is next, so it evens out after someone has stepped in.
    #[default]
    Fair,
    /// One after the other, whatever happens. If someone steps in, the next one is still the next one.
    Fixed,
    /// All of them, each time.
    Together,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "AnyChoice")]
pub struct Choice {
    pub value: String,
    pub label: String,
    /// The name of whoever it stands for. Tabs show their face then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// How many things are done there, and how many there are. Tabs with faces show it as a ring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<(u32, u32)>,
    /// In a form: whoever chooses it has the form saved there, see [`Doing::at`]. For a person it's where they can see it,
    /// so a choice with another place goes along when somebody picks them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Audience>,
    /// Whoever types one of these in a field that [reads](Field::reads) means this one, such as what was on a shopping list
    /// before. In lower case. One that ends with a space, such as `buy `, can stand before any of the others.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// The same for whole tasks, such as `water the plants`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AnyChoice {
    Same(Label),
    Both {
        value: Label,
        label: Label,
        #[serde(default)]
        person: Option<String>,
        #[serde(default)]
        progress: Option<(u32, u32)>,
        #[serde(default)]
        at: Option<Audience>,
        #[serde(default)]
        words: Vec<String>,
        #[serde(default)]
        tasks: Vec<String>,
    },
}

impl From<AnyChoice> for Choice {
    fn from(any: AnyChoice) -> Self {
        match any {
            AnyChoice::Same(Label(value)) => {
                let (words, tasks) = (vec![], vec![]);
                Self { label: value.clone(), value, person: None, progress: None, at: None, words, tasks }
            }
            AnyChoice::Both { value, label, person, progress, at, words, tasks } => {
                Self { value: value.0, label: label.0, person, progress, at, words, tasks }
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Words {
    Text(String),
    Whole(i64),
    Number(f64),
    Is(bool),
    Nothing(()),
}

impl From<Words> for String {
    fn from(words: Words) -> Self {
        match words {
            Words::Text(text) => text,
            Words::Whole(number) => number.to_string(),
            Words::Number(number) => number.to_string(),
            Words::Is(is) => if is { "✓" } else { "" }.into(),
            Words::Nothing(()) => Self::new(),
        }
    }
}

fn words<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    Words::deserialize(from).map(Into::into)
}

fn maybe_words<'de, D: Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
    let text: String = words(from)?;
    Ok((!text.is_empty()).then_some(text))
}

/// The screens of a home and what each of them has to say on Home.
pub type Glances = BTreeMap<Uuid, Glance>;
