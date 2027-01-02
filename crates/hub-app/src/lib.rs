//! What every part of the desktop app shares. A new feature, such as the calendar, is a crate that builds on this
//! one and on `hub-ui`, and gives the app a page to show.
//!
//! - [`online`] runs a call to the hub and brings the answer back to the user interface, and [`AskHub`] does so for a page.
//! - [`Loaded`] is something that comes from the hub and may still be on its way. [`Loaded::follow`] keeps it up to date
//!   when somebody else changes it, and [`could_not_load`] says that it did not come, with a way to try again.
//! - A [`Thing`] is what a window or a tab shows, such as a section, a chat or a photo. [`show`] opens it, or finds the
//!   window that has it already. [`InTab::shows`] is how a page says what it shows now.
//! - [`on_ai_news`] tells what happens with the assistant, over one line for the whole app.
//! - [`keep`] holds on to something for as long as somebody is signed in, and [`keep_in`] for as long as its tab is open.
//! - [`keep_half_written`] remembers what somebody has begun to write, for when they come back to it.
//! - [`own_folder`] is where the app keeps what belongs to whoever is signed in.
//! - [`can_undo`] lets people take back what they did, and [`gone`] also says so. [`did_not_work`] says that it didn't
//!   work.
//! - [`Account`] is who is signed in.
//! - [`HubIs`] says whether the hub answers. While it does not, pages go on with what this computer kept of its answers.
//! - [`HomeLocation`] is where the family lives, and [`HomeWeather`] what it is like outside.
//! - [`HomeBackground`] is the picture or the scene that somebody chose for behind it all.
//! - [`OtherHomes`] are the homes of friends, and what each of them sees.
//! - [`HomePeople`] finds somebody by their name, and `hub_ui::Avatar` shows their picture.
//! - [`share`] asks who can see something, whatever it is, and [`before_sharing`] lets the assistant have a look at it
//!   before it goes out.
//! - [`AccessChip`] says who can see something and where it is stored. It belongs next to everything that is somebody's.
//! - [`Section`] is a place to go in the app. Every feature exports one, and [`set_badge`] says that something new is
//!   there.
//! - [`arrangement`] is what somebody has changed about the pages: their names, their order, and which ones are hidden.
//! - [`nudge`] gets somebody's attention, also when they are busy with something else. Whatever comes up by itself asks
//!   [`reveals`] how much of it may be on the screen.
//! - [`now_doing`] shows quietly how far something is that takes long, while people do other things.
//! - [`awaited`] says that something is being downloaded that somebody needs now, such as the pictures of a background.
//! - [`show_on_desktop`] puts something on the desktop or on Home as a widget, from the page that it is on.
//! - [`stay_on`] keeps the screen on, and the app open, while people only look or talk.
//! - [`Reference::way`] opens anything that the search found or the wiki names, and [`open_thing`] what a notice or a task
//!   is about.
//! - [`AttachmentsOf`] knows what is attached to something, and what it is attached to.
//! - [`open`] shows a file in the program somebody likes to use for it.
//! - [`PlaceSearch`] is a field for a place on the map, and [`SavedPlaces`] offers those that people saved there.
//! - [`ModelPicker`] says which model the assistant uses at a place, and lets people choose another one. It belongs wherever
//!   the assistant works.
//! - [`changed_things`] shows what is different about something, such as what the assistant has changed.
//! - [`words`] says things the way the whole app says them.

mod access;
mod ai_news;
mod ai_sees;
mod arranged;
#[cfg_attr(target_family = "wasm", path = "ask_files_in_browser.rs")]
mod ask_files;
mod attachments;
mod audience;
#[cfg_attr(target_family = "wasm", path = "awake_in_browser.rs")]
mod awake;
mod background;
mod before_sharing;
mod below;
mod changed;
mod connections;
mod devices;
mod doing;
mod dragged;
mod each;
#[cfg_attr(target_family = "wasm", path = "extras_in_browser.rs")]
mod extras;
mod faces;
mod facts;
mod find_who;
mod groups;
mod half_written;
mod handed;
mod hub_form;
mod in_use;
mod kept;
mod leaf;
mod live;
mod loaded;
mod meant;
mod model_picker;
pub mod moments;
mod news;
mod nudge;
mod on_desktop;
mod online;
pub mod open;
mod own;
pub mod passkeys;
mod password_meter;
mod people_and_groups;
mod place_search;
mod print;
mod reference;
mod relation;
mod saved_places;
mod search_field;
mod section;
mod players;
mod send;
mod share;
mod standing;
mod takes;
mod taskbar;
pub mod tint;
mod to_dos;
mod told;
mod undo;
mod visible;
mod who;
mod windows;
pub mod words;

pub use access::{AccessChip, Fact, seen_sign, stands};
pub use ai_news::on_ai_news;
pub use ai_sees::{AiSeesRows, AskAiSees};
pub use arranged::{arrange, arrangement, follow_arrangement, hide_page, is_arranged, on_arrangement, when_arranged};
pub use ask_files::{Offer, PICTURES, ask_file, ask_files, ask_folder, ask_folders, ask_where_to};
pub use attachments::AttachmentsOf;
pub use audience::{
    Circles, audiences, faces, name_of_chosen, named_group, seen_by, seen_by_icon, seen_by_means, seen_by_members,
    seen_by_picture, seen_by_whom, things_for, who_can_see, who_can_see_and_change,
};
pub use background::HomeBackground;
pub use before_sharing::{Settled, before_sharing};
pub use below::{OfflineHelp, lines_below, live_line};
pub use changed::{change_details, changed_things, turn_back};
pub use connections::{AnyConnected, Connected, IsFor, Meant, Suits, ToConnect, icon_on_plate, sign_on_plate};
pub use devices::{ask_device_name, ask_to_sign_out, rename_device_button};
pub use doing::{Doing, all_doing, done_doing, now_doing, on_doing};
pub use dragged::{DraggedFiles, drag_label, for_a_moment};
pub use each::{each, each_of};
pub use extras::{Awaited, For, awaited, on_awaited};
pub use faces::{forget_face, picture_of_contact};
pub use facts::{HomeAssistant, HomeLocation, HomePeople, HomeWeather, OtherHomes, weather_icon};
pub use find_who::{AddWho, FindWho, WhoPicked};
pub use groups::{
    GroupPicture, GroupPictures, GroupWays, OnMade, add_group, add_group_with, delete_group, edit_group, group_deeds,
    group_face, group_sign, leave_group, open_group, remove_from_group, several_faces,
};
pub use half_written::{half_written, keep_half_written};
pub use handed::{Handed, HandedKind, Handles, Openers, open_address};
pub use hub_form::{Errand, HubForm};
/// Where to get the app.
pub use hub_release::RELEASES;
pub use hub_ui::Sign;
pub use in_use::{StaysOn, begin_to_use, is_somebody_here, keep_screen_on, longest_pause, stay_awake, stay_on};
pub use kept::{all_kept, keep, keep_in, kept, kept_in, let_go};
pub use leaf::Leaf;
pub use live::{
    Deed, Front, Live, LiveAbout, Shown, all_live, choose_live, close_live, end_live, front_of, has_live, live_in_pill,
    on_live, show_live, shows_live, when_live,
};
pub use loaded::{Loaded, TryAgain, could_not_load};
pub use meant::{all_names, meant};
pub use model_picker::{ModelPicker, icon_of_model, model_of_home};
pub use news::{
    HubIs, Turns, every_minute, fetch_again, last_heard, on_any_change, on_change, on_change_of, on_fetch_again,
};
pub use nudge::{
    About, Earlier, GoesOn, Line, Nudge, Or, Reveals, Says, Watched, choose_to_reveal, chosen_to_reveal,
    is_screen_locked, is_watched, line, nudge, nudge_all, nudges, others_watch, reveals, take_back, tell_about,
    tells_about,
};
pub use on_desktop::{OnDesktop, has_widgets, is_on_desktop, show_on_desktop, show_on_desktop_words};
pub use online::{
    AskHub, Online, Step, ask_hub, follow, follow_work, online, online_aside, online_at_quit, run_with, runtime, soon,
};
pub use own::{copies_of, folder_of, forget_account, own_folder};
pub use password_meter::password_meter;
pub use people_and_groups::choose_people_and_groups;
pub use place_search::{PlacePicked, PlaceSearch};
pub use print::{PRINTS_SECRETS, Print, print, print_when};
pub use reference::{Go, Opens, Reference, Spot, Ways, icon_of_kind, open_thing, open_thing_from_afar};
pub use relation::{Entered, Relation, ask_relation};
pub use saved_places::{PLACE_TOPICS, SavedPicked, SavedPlaces, icon_of, says_nothing};
pub use search_field::{OpenSearch, SEARCH_ADD_ASK, search_field};
pub use section::{
    AI_MODELS, ASSISTANT_MAY, BRING, Badges, CONNECTIONS, Create, Destination, Find, Goal, Hit, INSTRUCTIONS, INVITE,
    MODEL_RANKING, MODELS_BY_TASK, OWN_MODELS_BY_TASK, PEOPLE, Part, SKILLS, Section, Sections, Seen, Whose,
    access_rows, app_settings, catch_up, go_to, go_to_and, go_to_part, go_to_screen, go_to_screen_called,
    go_to_screen_called_and, invite, offer_access, on_badges, sections_within, set_badge, set_badges, when_badges,
};
pub use players::{
    FollowPlayers, NowPlaying, Player, Players, choose_player, follow_players, play_on, play_words, players_for,
};
pub use send::{SendFiles, can_send_files, send_files};
pub use share::{ToShare, hide_shared, share};
pub use standing::{Standing, StandingKind, StandingState, Standings, ThereFor, offer_standing};
pub use takes::Taker;
pub use taskbar::{OPEN, QUIET, Quick, app_id_of, fill_taskbar_menus, icon_path, keep_icons, when_icon_style};
pub use to_dos::{
    TO_DO, TaskEntered, TaskForm, TasksOf, add_tasks, add_to_do, add_to_do_button, can_undo_tasks, color_of_due,
    go_to_to_do, new_task, task_line, tick_task,
};
pub use told::Told;
pub use undo::{
    can_restore, can_undo, did_not_work, gone, gone_and, is_anything_done, keep_clear, say_here, undo, went_wrong,
};
pub use visible::{ForOthers, ask_for_whom, for_whom, seen_by_button, seen_by_option, visible_to, visible_to_others};
pub use who::{names, who};
pub use windows::{
    Asks, InTab, Thing, Things, app_id, bring_back, can_bring_back, close_own_windows, close_tab, close_window,
    count_window, desktop_frame, follow_start_window, follow_window, forget_window_set, frame, frame_on, gather,
    had_start_window, is_home, is_looked_at, is_on_top, is_opening, is_test_copy, keep_windows_for_later, known_place,
    new_tab, next_tab, on_windows_change, open_tab, open_window, open_window_set, own_section, own_window, plain_frame,
    remember_window, reopen_windows, save_window_set, save_windows, show, show_and, show_twice, show_window, shown_in,
    stay_on_top, tab_count, tab_to_window, thing, usual_place, when_none_is_left, window_count, window_sets,
    window_used_last,
};

use gpui_kit::{App, BorrowAppContext, Global, SharedString};
use hub_client::{
    Error, Session,
    protocol::{Me, TEST_HOME_PORT},
};

/// Who is signed in, for as long as the main part of the app is open.
#[derive(Clone)]
pub struct Account {
    pub session: Session,
    pub me: Me,
}

impl Global for Account {}

impl Account {
    pub fn session(cx: &App) -> Session {
        cx.global::<Self>().session.clone()
    }
}

/// Set when the hub turns out not to accept this device any more. The app watches it and goes back to signing in.
#[derive(Default)]
pub struct SignedOut(pub bool);

impl Global for SignedOut {}

/// Words for what went wrong, after telling the app if it means that the user is signed out.
pub fn failure(error: &Error, cx: &mut App) -> SharedString {
    if error.is_signed_out() {
        cx.update_global::<SignedOut, _>(|signed_out, _| signed_out.0 = true);
    }
    words::explain(error)
}

pub fn init(cx: &mut App) {
    cx.set_global(Online::start());
    cx.set_global(SignedOut::default());
    cx.set_global(Destination::default());
    cx.set_global(HomeLocation::default());
    cx.set_global(HomeWeather::default());
    cx.set_global(HomePeople::default());
    cx.set_global(OtherHomes::default());
    cx.set_global(Circles::default());
    cx.set_global(HomeAssistant::default());
    hub_client::people_write_like(hub_ui::region());
    news::init(cx);
    nudge::init(cx);
    windows::init(cx);
    below::init(cx);
    live::init(cx);
    taskbar::init(cx);
    in_use::init(cx);
    dragged::clean();
    faces::init(cx);
    extras::init(cx);
}

/// Who to sign in at the start, to try things out: `HOMEHUB_SIGN_IN=bob:123` is Bob in the test home on this computer,
/// and `bob:123@192.168.1.20` is somebody elsewhere. Such an app keeps its files apart from the real one. Not in the app
/// that people get.
pub struct TestAccount {
    pub username: String,
    pub password: String,
    pub hub: String,
}

pub fn test_account() -> Option<TestAccount> {
    let who = std::env::var("HOMEHUB_SIGN_IN").ok().filter(|_| cfg!(debug_assertions))?;
    let (username, rest) = who.split_once(':')?;
    let test_home = format!("127.0.0.1:{TEST_HOME_PORT}");
    let (password, hub) = rest.split_once('@').unwrap_or((rest, &test_home));
    Some(TestAccount { username: username.into(), password: password.into(), hub: hub.into() })
}

/// Where the app keeps its own files. What belongs to somebody goes in [`own_folder`]. A page in a browser keeps nothing.
#[cfg(target_family = "wasm")]
pub fn folder() -> Option<std::path::PathBuf> {
    None
}

/// Where the app keeps its own files. What belongs to somebody goes in [`own_folder`].
#[cfg(not(target_family = "wasm"))]
pub fn folder() -> Option<std::path::PathBuf> {
    match std::env::var_os("HOMEHUB_APP_DATA") {
        Some(folder) => Some(folder.into()),
        None => {
            let name = if test_account().is_some() { "test-app" } else { "app" };
            Some(dirs::data_local_dir()?.join("PrivateHomeHub").join(name))
        }
    }
}
