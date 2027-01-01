//! The look and feel of the desktop apps.
//!
//! The app is at home on the system it runs on: its font, its corners and its window buttons come from there. Whether
//! it is light or dark, its accent color and the material behind its windows come from there as well.
//!
//! - What each colour means is written down in [`Colors`]. Pages never make up their own.
//! - Colours, sizes and fonts come from `cx.style()`. Text gets them with [`StyledText`].
//! - Things that belong together go in a [`Card`], or on [`glass`] in front of a picture. A [`Tile`] leads somewhere.
//! - The light of a day, from night to night, is in [`daylight`].
//! - What the graphics card draws and what moves by itself is a [`live::Live`].
//! - What appears uses [`motion::Appears`]. Controls bring their own movement.
//! - One page takes the place of another with [`turns`], which waits until the next one is there.
//! - A page about somebody has the colors of their picture behind its top, see [`screen_about`].
//! - What is longer than its place uses [`Scrolls`], which brings a bar that shows where you are.
//!
//! To see the app in another light, start it with `HUB_THEME` set to `light` or `dark`. `HUB_STYLE` set to `windows`,
//! `macos` or `gnome` shows how it looks on another system.

mod ambience;
mod apart;
mod app_icon;
mod arranged;
mod assistant_icon;
mod busy;
mod button;
mod cancel;
mod chat;
mod cheer;
mod choose;
mod chosen;
mod code_colors;
mod code_field;
mod colors;
mod copyable;
mod covered;
pub mod daylight;
mod details;
mod dialog;
mod drag_picture;
mod drawer;
mod effects;
mod emoji;
mod face_tabs;
mod faces;
mod field;
mod file_icon;
mod file_kind;
mod flyout;
mod focus;
mod form;
mod frame;
mod glass;
mod glide;
mod ground;
mod halo;
mod home_tile;
mod icon;
mod icon_choice;
mod in_front;
mod in_view;
mod knob;
#[cfg(target_os = "windows")]
mod known_folder;
mod lasso;
mod leaf;
mod list_keys;
pub mod live;
mod message_keys;
pub mod motion;
mod moving;
mod name;
mod nearby;
pub mod on_desktop;
mod on_photo;
mod order;
mod outside;
mod page;
mod painting;
mod parts;
mod passing;
mod peek;
mod people;
mod picture;
mod pull;
mod region;
mod scene_preview;
mod scroll;
mod secret;
mod settle;
mod shelf;
mod shortcuts;
mod sign;
mod slider;
mod smooth;
mod spring;
mod steps;
mod style;
mod swatches;
mod system;
mod taskbar;
#[cfg_attr(not(target_os = "windows"), allow(dead_code, reason = "only Windows has such a taskbar"))]
mod taskbar_field;
mod tick;
mod tools;
mod travel;
mod turn;
#[cfg_attr(target_family = "wasm", path = "watch/none.rs")]
mod watch;
mod window;
mod window_glass;
mod window_icon;
mod writing;

pub use ambience::screen_about;
pub use apart::{Alone, Apart, Does, alone, apart};
pub use app_icon::{AppIcon, IconStyle};
pub use arranged::{Arranged, set_arranged};
pub use assistant_icon::{AssistantIcon, AssistantLight};
pub use busy::{Busy, share_ring};
pub use button::{Button, Kind, Link};
pub use cancel::{cancel, go_back, leads_back};
pub use chat::{floats_below, height_below, messages, stays_above};
pub use cheer::{Cheer, cheer};
pub use choose::{
    Choice, DateField, Menu, MenuRows, ON_OFF, Opened, Picked, Pictured, RightClickMenu, Segmented, Shown, date_state,
    floats, is_menu_open, menu, menu_at, menu_layer, on_off, open_menu, open_menu_above, options, switch,
};
pub use chosen::{Chosen, choose_button, chosen_bar};
pub use code_colors::code_colors;
pub use code_field::CodeField;
pub use colors::{Colors, contrast, hue, legible};
pub use copyable::{CopyButton, Copyable};
pub use details::{DetailRows, Details};
pub use dialog::{
    AROUND_DIALOG, Asked, Sure, close_dialog, close_dialog_then, close_dialogs, closes_by_itself, dialog_buttons,
    dialog_content, dialog_content_above, dialog_room, expect_height, open_beside, open_dialog, open_one_beside,
    waits_for_a_dialog,
};
pub use drag_picture::drag_picture;
pub use drawer::{
    AfterClick, Beside, beside_list, close_list, hides_list, list_folds, list_room, observe_lists, open_list,
    start_without_list, toggle_list, with_list,
};
pub use effects::{
    AboutEffects, Effects, EffectsChoice, about_effects, choose_effects, effects, effects_anywhere, effects_choice,
    init_effects, when_effects_change,
};
pub use emoji::{EmojiPicker, PickedEmoji, PickedNone, Picture, emoji_row, languages};
pub use face_tabs::{FaceTab, FaceTabs};
pub use faces::{Face, Faces, Wanted};
pub use field::{Field, LongField, go_on_with, is_searching};
pub use file_icon::FileIcon;
pub use flyout::{Flyout, flyout};
pub use focus::{KeyboardFocus, Reachable, ring_inside};
pub use form::{
    FORM_PICTURE, FormGroup, FormOption, Labeled, form_block, form_clickable, form_item, form_name, form_row,
    form_words, is_in_group,
};
pub use frame::{
    Edge, KnownSides, Side, Toolbar, WindowMenu, drag_area, forget_window, list_title, on_page, page_bounds,
    page_width, screen, screen_behind, set_corner, set_rail, set_tabs, show_window_menu, side, side_heading, side_icon,
    side_item, side_item_with, side_title, side_width, side_widths, status_bar, to_go_to, tools_height, up_and_down,
    window_menu_button, with_title_sign,
};
pub use glass::{
    FLOATING_SHADOW, Glass, OnGlass, Touch, capsule, clear_glass, dock_glass, floating_sheet, glass, is_glass, pane,
    paper, raised, sheet, well,
};
pub use glide::{glides, takes_steps};
pub use ground::{ground, ground_for};
pub use halo::halo;
pub use home_tile::{
    HomeTile, TILE_PICTURE, TILE_RADIUS, TILE_ROW, faces_wide, large_number, tile_faces, tile_figure, tile_icon,
    tile_more, tile_name, tile_number, tile_picture, tile_row, tile_words,
};
pub use hub_glass::spark::Mood;
pub use hub_icons::Look as IconLook;
pub use hub_words::{is_markdown, is_text, search_key};
pub use icon::{Assets, Icon, SizedIcon, logo};
pub use icon_choice::{IconChoice, IconChosen, fitting_icon};
pub use in_front::{foremost, in_front};
pub use in_view::InView;
#[cfg(target_os = "windows")]
pub use known_folder::screenshots_folder;
pub use lasso::{Lasso, Lassoed, begin as begin_lasso, give_up as give_up_lasso, lasso, on_scrolled};
pub use leaf::Leaf;
pub use list_keys::{ListKey, ListKeys, Rows};
pub use message_keys::{MessageKeys, ToField, ToMessages, only_said};
pub use moving::MovingPicture;
pub use name::AskName;
pub use nearby::Nearby;
pub use on_photo::{OnPhoto, by_night, in_danger, in_message, main_row, on_glass, over_photo};
pub use order::{Branch, Order, branches, in_order};
pub use outside::{Backdrop, BackdropPhoto, Place, Sky, Weather, expect_scene, set_scene};
pub use page::{
    CARD_EDGE, LineAbove, PAGE_EDGE, PAGE_WIDTH, empty_page, empty_page_with, heading, heading_with, intro, leads_to,
    note_width, offer, page, page_column, row, row_icon, row_within, section, section_with, short_row, signed_section,
};
pub use painting::Painting;
pub use parts::{
    Card, Door, FRONT, Launcher, Notice, Stand, Tile, Tone, badge, behind_lines, details_row, edges, fold_arrow, front,
    head, icon_badge, letter_tile, name_and_time, plate, progress_ring, progress_ring_on, quiet_badge, two_lines,
    words_below,
};
pub use passing::passing;
pub use peek::{Close, Peek};
pub use people::{
    Avatar, Changeable, GROUP, LEAST_FACE, ORGANIZATION, Portrait, Profile, colors_of, emoji_face, group_tile,
    has_room_for_two, home_sign, together,
};
pub use picture::{blue_first, brought, for_screen, read_picture};
pub use pull::{pull_edge, pulled};
pub use region::{Region, region};
pub use scene_preview::ScenePreview;
pub use scroll::{Scrolls, place, scroll_to_opened, scroll_to_place, with_bar};
pub use secret::secret_groups;
pub use settle::{Settles, Settling, settling};
pub use shelf::{Shelf, Wide, shelf, stand};
pub use shortcuts::{Shortcuts, key_caps, shortcut, show_shortcuts};
pub use sign::{OneOfTwo, Sign};
pub use slider::Slider;
pub use smooth::{JustClosed, Smooth, smooth};
pub use spring::{Spring, Springs};
pub use steps::steps;
pub use style::{
    ActiveStyle, Appearance, Follows, Letters, Metrics, Outlook, Platform, ReadingFont, Style, StyledText, TEXT_FONTS,
    TextSize, font_for_pictures, high, home_place, outlook, pt, set_night, set_place, set_weather, small_letters, wide,
};
pub use swatches::{Swatch, Swatches};
pub use system::{AccentColor, lets_through};
pub use taskbar::{
    Going, TaskbarGroup, TaskbarMarks, TaskbarTask, clock_icon, icon_file_changed, is_opened_by_another, program,
    set_taskbar_group, set_taskbar_marks, set_taskbar_tasks,
};
pub use taskbar_field::{FieldDeed, FieldLook, TaskbarField};
pub use tick::{CheckBox, Tick};
pub use tools::Tools;
pub use travel::{Travels, travels};
pub use turn::{Arrival, Coming, PATIENCE, Turn, came_with_page, turns};
pub use watch::mark;
pub use window::{
    CAN_STAY_ON_TOP, TitleBar, WindowMenuArea, app_window_options, before_closing, buttons_without_maximize,
    come_back_to_front, floating_options, hide_from_captures, is_screen_taken, keep_on_top, left_of_window,
    let_others_come_to_front, mark_windows, never_take_keys, number_of, remove_system_shadow, screen_in_use,
    see_through, set_size, set_title, take_clicks_in, unused_for, window_buttons, window_options,
};
pub use window_glass::{Transparency, can_see_through_windows, page_fill, remember_glass_in};
pub use window_icon::{IconFile, IconPainter, keep_icon_file, set_window_emoji, set_window_face, set_window_icon};
pub use writing::{SendButton, Sends, writing_bar, writing_field, writing_height, writing_line, writing_tool};

use gpui_kit::App;

/// Call once, right after the app has started with [`Assets`].
pub fn init(cx: &mut App) {
    gpui_kit::init(cx);
    cx.set_tooltip_times(motion::TOOLTIPS);
    style::init(cx);
    on_photo::init(cx);
    dialog::init(cx);
    // Before the menus, so that it knows whether Escape was for one of those.
    drawer::init(cx);
    choose::init(cx);
    cx.set_global(Faces::default());
    turn::init(cx);
    watch::init(cx);
}
