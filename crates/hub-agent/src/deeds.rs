//! What people do in the app, for the AI.
//!
//! Each deed is a request that the app makes too. The hub answers it for the person the AI works for, by the same rules
//! as if they had pressed the button, so a deed can never do more than they may. What does not belong in here stays
//! with people: passwords, keys, who may sign in, and everything that needs a screen.
//!
//! A new feature adds its lines to [`DEEDS`], and needs a tool of its own only if the AI has to get it in another form.

use std::sync::Arc;

use futures::future::BoxFuture;
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Makes requests to the hub from within.
pub trait Hands: Send + Sync {
    /// Answers with the status and the body, which is null if there is none.
    fn ask(&self, user: Uuid, request: HubRequest) -> BoxFuture<'_, anyhow::Result<(u16, Value)>>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct HubRequest {
    pub method: &'static str,
    /// With the query, such as `/calendar/find?time_zone=Europe%2FOslo`.
    pub path: String,
    pub body: Option<Value>,
}

/// What a deed means for others, and with that when somebody has to say yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Changes nothing.
    Looks,
    /// Changes something that belongs to the person, and can be taken back.
    Mine,
    /// Changes what others see, and can be taken back, or asks a service on the internet something. Asks once the conversation knows something private.
    Shared,
    /// Cannot be taken back, or lets something leave the home. Always asks.
    Final,
}

pub struct Deed {
    pub name: &'static str,
    pub method: &'static str,
    /// Names in braces, and those after a question mark, are taken from what the AI gives. `time_zone` is known.
    pub path: &'static str,
    /// What it does and how to take it back, for the AI.
    pub about: &'static str,
    /// What to give, in the notation of TypeScript. Empty if nothing.
    pub input: &'static str,
    pub effect: Effect,
    /// Whether the answer is only for this person.
    pub private: bool,
    /// Leaves out what the AI does not need.
    pub shorten: Option<fn(Value) -> Value>,
}

const fn deed(
    name: &'static str,
    method: &'static str,
    path: &'static str,
    effect: Effect,
    input: &'static str,
    about: &'static str,
) -> Deed {
    Deed { name, method, path, about, input, effect, private: true, shorten: None }
}

impl Deed {
    /// Everybody at home gets the same answer.
    const fn open(self) -> Self {
        Self { private: false, ..self }
    }

    const fn shortened(self, by: fn(Value) -> Value) -> Self {
        Self { shorten: Some(by), ..self }
    }
}

use Effect::{Final, Looks, Mine, Shared};

/// What a theme is made of, see `hub-themes`.
const THEME: &str = "\
{ id?, name: string, about: string (a few words on what there is to see),
  tones: { night: \"#rrggbb\" (very dark, the frame of windows in dark mode), day: \"#rrggbb\" (very light, the same in \
light mode), accent: \"#rrggbb\" (buttons, selection, icons) } | null (colors of the system),
  scene: \"none\" | \"earth\" | \"moon\" | \"mars\" | \"saturn\"
    | { powder: { colors: [color, color, color, color], behind: color (dark) } }
    | { land: { sky?: [top, middle, horizon], stars?, northern_lights?, clouds?, mist?, snow?, steep?, fireworks?, flowers? \
(each 0 to 1), light?: { x, y (-1 to 1), size, glow (0 to 1), color, lit (0 to 1, less is a moon) }, horizon? (-1 to 1), \
ridges? (2 to 9), far?: color, near?: color, ground?: color, trees?: { kind: \"fir\" | \"round\", colors: [color, color], size }, \
water?: height (-1 to 0.5) | null, falls?: { kind: \"snow\" | \"petals\" | \"leaves\" | \"fireflies\", colors: [color, color], \
amount } | null, lamps?: color, bright?: [color, color] (northern lights, fireworks and flowers), \
stands?: \"town\" | \"palace\" | \"decorated_tree\" | null, floating_lamps?: boolean, lanterns?: boolean, \
shape?: 0 to 255 (another number, another skyline) } }
    (behind the sign-in and Home. Words lie on the left, so keep the light on the right and the sky rather dark),
  when?: { holiday: { day: id of a special day such as \"diwali\", or \"MM-DD\", before: days, after: days } } | null }";

pub static DEEDS: &[Deed] = &[
    // People
    deed("people.list", "GET", "/people", Looks, "", "Everybody at home, and who has an account.").open(),
    deed(
        "people.add",
        "POST",
        "/people",
        Shared,
        "{ name: string }",
        "Adds somebody without an account, such as a child.",
    )
    .open(),
    deed(
        "people.rename",
        "PUT",
        "/people/{id}/name",
        Shared,
        "{ id, name: string }",
        "Take it back with the old name.",
    )
    .open(),
    deed(
        "people.birthday",
        "PUT",
        "/people/{id}/birthday",
        Shared,
        "{ id, body: \"2019-05-17\" | null }",
        "Their birthday, which the calendar shows every year.",
    )
    .open(),
    deed("people.remove", "DELETE", "/people/{id}", Final, "{ id }", "Only for somebody without an account.").open(),
    deed("assistant.rename", "PUT", "/assistant/name", Shared, "{ name: string }", "What the whole family calls you.")
        .open(),
    // Calendars
    deed(
        "calendars.list",
        "GET",
        "/calendars",
        Looks,
        "",
        "All calendars with their ids and versions, and where their events come from.",
    ),
    deed(
        "calendars.find",
        "POST",
        "/calendar/find?time_zone",
        Shared,
        "{ text: string }",
        "Finds out what an address of a calendar on the internet leads to, before you add it.",
    )
    .open(),
    deed(
        "calendars.special_days",
        "GET",
        "/calendar/special-days?time_zone",
        Looks,
        "",
        "The catalogue of moon phases, feasts of all cultures and other days, with their ids.",
    )
    .open(),
    deed(
        "calendars.add",
        "POST",
        "/calendars",
        Shared,
        "{ audience: \"family\" | \"only_me\", name: string, description?: string, color: \"#3F7AE0\", icon?: one emoji, content?: \
         { type: \"events\" } | { type: \"followed\", address: string } | { type: \"combined\", calendars: id[] } | \
         { type: \"special_days\", days: id[] } | { type: \"holidays\", country?: \"NO\", region?: string } }",
        "Take it back with calendars.delete.",
    ),
    deed(
        "calendars.change",
        "PUT",
        "/calendars/{id}",
        Shared,
        "{ id, version: number, and everything calendars.add takes except for audience }",
        "Give all of it as calendars.list shows it, with what should be different. Take it back the same way.",
    ),
    deed(
        "calendars.share",
        "POST",
        "/calendars/{id}/share",
        Shared,
        "{ id, audience: \"family\" | \"only_me\" }",
        "Shows a calendar with all its events to the family, or keeps it to the person again.",
    ),
    deed("calendars.delete", "DELETE", "/calendars/{id}", Final, "{ id }", "With all events in it."),
    // What the hub noticed
    deed(
        "notices.list",
        "GET",
        "/notices?time_zone",
        Looks,
        "",
        "What is the matter for the person in the days ahead, the most important first: clashes, nobody free to fetch a \
         child, letters that wait, chores that are late. Do not tell others what is private.",
    ),
    deed(
        "notices.press",
        "POST",
        "/notices/press?time_zone",
        Shared,
        "{ id, with: what is in `touch` of one of its presses }",
        "Does what a button on a notice does. What it answers under `back` takes it back with notices.take_back.",
    ),
    deed(
        "notices.take_back",
        "POST",
        "/notices/take-back?time_zone",
        Shared,
        "{ id, with: what notices.press answered under `back` }",
        "Takes back what a press did.",
    ),
    deed(
        "notices.wave_off",
        "POST",
        "/notices/wave-off?time_zone",
        Mine,
        "{ id }",
        "Leaves one notice out from now on. Take it back with notices.bring_back.",
    ),
    deed(
        "notices.bring_back",
        "POST",
        "/notices/bring-back?time_zone",
        Mine,
        "{ id }",
        "Shows a notice again that was waved off.",
    ),
    deed(
        "notices.want",
        "PUT",
        "/notices/kinds",
        Mine,
        "{ kind: string, wanted: boolean }",
        "Whether the person wants to hear of a sort of notice at all. Only when they say so.",
    ),
    // How the apps look
    deed(
        "themes.list",
        "GET",
        "/themes?time_zone",
        Looks,
        "",
        "All themes for the apps, the one that the person chose, and when the themes of holidays take its place. Read it \
         before you make one: those that come with the app show what a good one is like.",
    ),
    deed(
        "themes.choose",
        "PUT",
        "/themes/choice",
        Mine,
        "{ theme: id, seasons: boolean, holidays: boolean, without: id[] }",
        "What the person's apps look like on all their devices. `seasons` and `holidays` let the themes of the season and of \
         holidays take the place of `theme`, except those in `without`. Keep what they did not ask to change.",
    ),
    deed("themes.make", "POST", "/themes", Shared, THEME, "Adds a theme that everyone at home can choose. It does not \
        choose it. Answers with its id.").open(),
    deed("themes.change", "PUT", "/themes/{id}", Shared, THEME, "Replaces a theme made at home, so give all of it. The \
        apps show the change at once.").open(),
    deed("themes.delete", "DELETE", "/themes/{id}", Final, "{ id }", "Only one that was made at home.").open(),
    // Letters
    deed(
        "letters.list",
        "GET",
        "/papers",
        Looks,
        "",
        "Letters, invoices and invitations that somebody handed in, and what the hub proposes to add because of them.",
    ),
    deed(
        "letters.hand_in",
        "POST",
        "/papers",
        Mine,
        "{ files: id[] }",
        "Has the hub read a letter that is among the files. It then proposes events, reminders and chores.",
    ),
    deed(
        "letters.accept",
        "POST",
        "/papers/{id}/accept",
        Mine,
        "{ id, body: { proposal: id }[] }",
        "Adds what a letter leads to. Take it back with letters.take_back.",
    ),
    deed(
        "letters.dismiss",
        "POST",
        "/papers/{id}/{proposal}/dismiss",
        Mine,
        "{ id, proposal: id }",
        "Turns a proposal down. It can still be accepted later.",
    ),
    deed(
        "letters.take_back",
        "POST",
        "/papers/{id}/{proposal}/take-back",
        Mine,
        "{ id, proposal: id }",
        "Removes what was added because of a proposal.",
    ),
    // Mail, for which there are also tools of its own
    deed(
        "mail.mailboxes",
        "GET",
        "/mail/mailboxes",
        Looks,
        "",
        "The person's mailboxes with their folders, and whether the hub still gets in. They add one in the app, under Mail.",
    )
    .shortened(mailboxes),
    deed("mail.drafts", "GET", "/mail/drafts", Looks, "", "Mail that the person has begun to write or that did not go out."),
    deed(
        "mail.remember",
        "POST",
        "/mail/threads/{id}/remember",
        Mine,
        "{ id }",
        "Has the hub read a conversation like a letter, and propose events, reminders and bills because of it. For the \
         rest, see letters.list.",
    ),
    deed(
        "mail.unsubscribe",
        "POST",
        "/mail/threads/{id}/unsubscribe",
        Final,
        "{ id }",
        "Tells whoever sends a newsletter to stop.",
    ),
    deed("letters.share", "POST", "/papers/{id}/share", Final, "{ id }", "Shows a letter to everybody at home."),
    // Photos and files, for which there are also tools that take many at once
    deed("photos.order", "GET", "/photos/order/spaces", Looks, "", "Whether the hub keeps photos in order by itself."),
    deed(
        "photos.keep_order",
        "PUT",
        "/photos/order/spaces",
        Shared,
        "{ space: \"household\" | \"private\", on: boolean }",
        "Turns on or off that the hub makes albums, finds the best of nearly equal photos, and sets screenshots and \
         papers apart. What it did stays.",
    ),
    deed(
        "photos.folder_apart",
        "PATCH",
        "/files/{id}",
        Shared,
        "{ id, keep_out_of_photos: boolean }",
        "Keeps what is in a folder out of Photos, such as scans of letters, or shows it there again.",
    ),
    deed("photos.heart", "PUT", "/files/{id}/heart", Shared, "{ id }", "Take it back with photos.no_heart."),
    deed("photos.no_heart", "DELETE", "/files/{id}/heart", Shared, "{ id }", "Takes the person's heart back."),
    deed(
        "photos.details",
        "GET",
        "/files/{id}/details",
        Looks,
        "{ id }",
        "Hearts and comments on a photo, and what is known about it.",
    ),
    // Posts
    deed(
        "posts.list",
        "GET",
        "/posts?count",
        Looks,
        "{ count?: number }",
        "The newest posts of the family and of friends in other homes, with what people said about them. Homes are \
         those that see a post apart from this one.",
    )
    .shortened(posts),
    deed(
        "posts.write",
        "POST",
        "/posts",
        Final,
        "{ text: string, photos?: ids of photos, homes?: ids of other homes that see it too, from homes.list }",
        "Writes a post in the name of the person. Everybody at home sees it at once, also photos that were private.",
    ),
    deed(
        "posts.change",
        "PATCH",
        "/posts/{id}",
        Final,
        "{ id, text?: string, photos?: ids, homes?: ids }",
        "Changes a post of the person. What you give takes the place of what was there.",
    ),
    deed("posts.remove", "DELETE", "/posts/{id}", Final, "{ id }", "Deletes a post, with all that was said about it."),
    deed(
        "photos.clear_copies",
        "DELETE",
        "/photos/order/{id}/copies",
        Shared,
        "{ id }",
        "Moves the copies that the hub found into the trash. The id is the one of what the hub did, from browse_files.",
    ),
    deed(
        "photos.edit",
        "PUT",
        "/files/{id}/edit",
        Shared,
        "{ id, turns: 0 to 3 quarters clockwise, tilt: -45 to 45 degrees, crop: { x, y, width, height } }",
        "Turns, straightens and crops a photo, with crop in shares of 1 after turning. The original is kept: turns 0, \
         tilt 0 and the whole crop bring it back.",
    ),
    deed(
        "photos.on_home",
        "PUT",
        "/photos/home",
        Mine,
        "{ shows: \"mix\" | { album: id } | { photo: id }, changes: \"every_time\" | \"hourly\" | \"daily\" }",
        "Which photos the person sees at the top of Home. Usually mix and daily.",
    ),
    // The home
    deed(
        "weather",
        "GET",
        "/weather?latitude&longitude",
        Looks,
        "{ latitude?: number, longitude?: number }",
        "The weather in the coming hours and days, at home if you give no place. In °C, mm and m/s. null if the owner \
         has not turned the weather on.",
    )
    .open()
    .shortened(weather),
    deed("home.location", "GET", "/home/location", Looks, "", "Where the home is.").open(),
    deed(
        "places.find",
        "GET",
        "/locations?search",
        Shared,
        "{ search: string }",
        "Finds an address with a map service on the internet, which gets to see what you search for.",
    )
    .open(),
    deed(
        "home.move",
        "PUT",
        "/home/location",
        Shared,
        "{ address: string, latitude: number, longitude: number, country?: \"NO\" }",
        "Where the home is, for the weather, holidays and maps. Only the owner. Take it back with the old place.",
    )
    .open(),
    deed(
        "photo_sources.list",
        "GET",
        "/sources",
        Looks,
        "",
        "Other systems the hub brings photos over from, such as Immich, and how far it is.",
    ),
    deed("photo_sources.look", "POST", "/sources/{id}/look", Mine, "{ id }", "Asks one of them now what is new."),
    // The house. use_devices switches things, and look_at_plugins knows the plugins
    deed(
        "devices.change",
        "PATCH",
        "/house/{id}",
        Shared,
        "{ id, name?: string, room?: string, hidden?: boolean }",
        "Calls a device something else for everybody, puts it in another room, or hides it. An empty name brings back the \
         one it came with.",
    ),
    deed(
        "plugins.pause",
        "POST",
        "/plugins/{id}",
        Shared,
        "{ id, paused: boolean }",
        "Stops a plugin for a while, or lets it go on. Only for the owner.",
    ),
    deed(
        "plugins.remove",
        "DELETE",
        "/plugins/{id}",
        Final,
        "{ id }",
        "Takes a plugin out, with its devices and everything it wrote. Only for the owner.",
    ),
    // Safety
    deed(
        "backups.list",
        "GET",
        "/backups",
        Looks,
        "",
        "Where copies of the hub are, when the last one was made and whether something is wrong. Only for the owner.",
    ),
    deed("backups.run", "POST", "/backups/run", Mine, "", "Makes copies now instead of tonight. Only for the owner."),
    deed(
        "restore_points.list",
        "GET",
        "/restore-points",
        Looks,
        "",
        "Earlier states of everything the family shares that one can go back to. Going back is up to the owner, in the \
         app.",
    ),
    deed(
        "restore_points.add",
        "POST",
        "/restore-points",
        Mine,
        "{ label: string }",
        "Keeps the state of this moment, before something risky. Only for the owner.",
    ),
    deed(
        "devices.list",
        "GET",
        "/devices",
        Looks,
        "",
        "Where the person is signed in, such as to find a lost phone. Signing one out is up to them, in the settings.",
    ),
    deed(
        "apps.list",
        "GET",
        "/apps",
        Looks,
        "",
        "Apps that other people made and that the person connected to the hub.",
    ),
    deed(
        "homes.list",
        "GET",
        "/homes",
        Looks,
        "",
        "Homes of friends that are connected with this one, who can be found there, and what this home shares with each. `decides_for` are the people here for whom the person can use homes.let_find.",
    ),
    deed(
        "homes.invite",
        "POST",
        "/homes/invitations",
        Final,
        "{ find: string[] /* people of this home who can be found from there */ }",
        "Makes an invitation for another home. The person sends the link to the friends. It works once, for a week. Only for the owner.",
    ),
    deed(
        "homes.connect",
        "POST",
        "/homes",
        Final,
        "{ link: string, find: string[] /* people of this home who can be found from there */ }",
        "Accepts the invitation of another home. Only for the owner.",
    ),
    deed(
        "homes.let_find",
        "PUT",
        "/homes/{home}/found",
        Final,
        "{ home: string, person: string, on: boolean }",
        "Lets somebody of this home be found from another one, with name and picture, or not any more.",
    ),
    deed(
        "photos.share_album",
        "PUT",
        "/albums/{album}/homes/{home}",
        Final,
        "{ album: string, home: string }",
        "Lets another home see an album, with everything that is added later, but not where photos were taken. homes.list knows the homes.",
    ),
    deed(
        "photos.stop_sharing_album",
        "DELETE",
        "/albums/{album}/homes/{home}",
        Shared,
        "{ album: string, home: string }",
        "Takes back that another home may see an album.",
    ),
    deed(
        "homes.stop_sharing",
        "DELETE",
        "/homes/{home}/shares/{share}",
        Shared,
        "{ home: string, share: string }",
        "Takes back something that another home may see.",
    ),
    deed(
        "homes.end",
        "DELETE",
        "/homes/{home}",
        Final,
        "{ home: string }",
        "Ends the connection with another home. Everything shared with it is taken back. Only for the owner.",
    ),
];

pub fn find(name: &str) -> Option<&'static Deed> {
    DEEDS.iter().find(|deed| deed.name == name.trim())
}

/// All of them, one per line, for the description of the tool.
pub fn list() -> String {
    let lines = DEEDS.iter().map(|deed| {
        let input = if deed.input.is_empty() { String::new() } else { format!(" {}", deed.input) };
        format!("- {}{input}: {}", deed.name, deed.about)
    });
    lines.collect::<Vec<_>>().join("\n")
}

impl Deed {
    /// The request that does it. An error says what is missing, for the AI.
    pub fn request(&self, mut input: Map<String, Value>, time_zone: &str) -> Result<HubRequest, String> {
        let (path, asked) = self.path.split_once('?').unwrap_or((self.path, ""));
        let mut whole = String::new();
        for part in path.split('/').skip(1) {
            whole.push('/');
            match part.strip_prefix('{').and_then(|part| part.strip_suffix('}')) {
                Some(name) => {
                    let given = input.remove(name).and_then(|given| given.as_str()?.trim().parse::<Uuid>().ok());
                    whole.push_str(
                        &given.ok_or_else(|| format!("{} needs {name}, which is an id", self.name))?.to_string(),
                    );
                }
                None => whole.push_str(part),
            }
        }
        let mut query = Vec::new();
        for name in asked.split('&').filter(|name| !name.is_empty()) {
            let given = if name == "time_zone" { Some(json!(time_zone)) } else { input.remove(name) };
            let given = given.and_then(|given| match given {
                Value::Null => None,
                Value::String(text) => Some(text),
                other => Some(other.to_string()),
            });
            query.extend(given.map(|given| format!("{name}={}", in_an_address(&given))));
        }
        if !query.is_empty() {
            whole += &format!("?{}", query.join("&"));
        }
        let body = match input.remove("body") {
            Some(body) => Some(body),
            None if self.method == "GET" || self.input.is_empty() => None,
            None => Some(Value::Object(input)),
        };
        Ok(HubRequest { method: self.method, path: whole, body })
    }
}

pub fn in_an_address(text: &str) -> String {
    let is_plain = |byte: &u8| byte.is_ascii_alphanumeric() || b"-._~".contains(byte);
    let bytes =
        text.bytes().map(|byte| if is_plain(&byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") });
    bytes.collect()
}

/// Which folders there are is worth knowing, their ids are not.
fn mailboxes(mut all: Value) -> Value {
    for mailbox in all.as_array_mut().into_iter().flatten() {
        let folders =
            mailbox["folders"].as_array().into_iter().flatten().map(|folder| folder["name"].clone()).collect();
        mailbox["folders"] = Value::Array(folders);
        mailbox["service"] = mailbox["service"]["name"].clone();
    }
    all
}

/// The next day and a half by the hour, and the days after that.
fn weather(mut forecast: Value) -> Value {
    if let Some(hours) = forecast["hours"].as_array_mut() {
        let now = jiff::Timestamp::now();
        let is_over = |hour: &Value| {
            let from = hour["from"].as_str().and_then(|from| from.parse::<jiff::Timestamp>().ok());
            from.is_none_or(|from| from + jiff::SignedDuration::from_hours(1) < now)
        };
        hours.retain(|hour| !is_over(hour));
        hours.truncate(36);
        for hour in hours.iter_mut().filter_map(Value::as_object_mut) {
            hour.retain(|name, _| {
                ["from", "sky", "temperature", "precipitation", "chance", "wind"].contains(&name.as_str())
            });
        }
    }
    forecast
}

/// Without what only an app needs to draw the photos.
fn posts(mut page: Value) -> Value {
    for post in page["posts"].as_array_mut().into_iter().flatten() {
        for photo in post["photos"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
            photo.retain(|name, _| ["id", "taken_at", "video"].contains(&name.as_str()));
        }
    }
    page
}

/// Set once the hub has started, and empty again when it stops.
pub type Held = std::sync::RwLock<Option<Arc<dyn Hands>>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn given(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn requests_are_put_together() {
        let id = Uuid::from_u128(7);
        let made = find("people.rename").unwrap().request(given(json!({ "id": id, "name": "Leo" })), "UTC").unwrap();
        assert_eq!((made.method, made.path), ("PUT", format!("/people/{id}/name")));
        assert_eq!(made.body, Some(json!({ "name": "Leo" })));
        let made = find("people.birthday").unwrap().request(given(json!({ "id": id, "body": null })), "UTC").unwrap();
        assert_eq!(made.body, Some(Value::Null));
        let made = find("places.find").unwrap().request(given(json!({ "search": "Åsgata 1" })), "UTC").unwrap();
        assert_eq!((made.path.as_str(), made.body), ("/locations?search=%C3%85sgata%201", None));
        let made = find("calendars.find").unwrap().request(given(json!({ "text": "x" })), "Europe/Oslo").unwrap();
        assert_eq!(made.path, "/calendar/find?time_zone=Europe%2FOslo");
        // Nothing but an id gets into the path.
        let wrong = find("people.remove").unwrap().request(given(json!({ "id": "../devices" })), "UTC");
        assert!(wrong.unwrap_err().contains("needs id"));
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<_> = DEEDS.iter().map(|deed| deed.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), DEEDS.len());
    }
}
