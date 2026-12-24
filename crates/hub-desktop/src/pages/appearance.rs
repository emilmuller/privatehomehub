use std::{collections::HashMap, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FontWeight, Role, SharedString, Window, div, px};
use hub_app::{HomeLocation, HomeThemes, Section};
use hub_files_ui::PhotoOfTheDay;
use hub_themes::{Choice, Scene, Season, Theme, Themes, When};
use hub_ui::{
    ActiveStyle, Appearance, Button, Card, Icon, Notice, PAGE_WIDTH, Place, Segmented, StyledText, ThemePreview, Tick,
    Tone, home_place, page, page_width, row, smooth, switch, worn,
};
use jiff::{ZonedDateTime, civil::Date};

use crate::look;

pub const APPEARANCE: Section = Section::new("appearance", "Appearance", Icon::Named("art"), |window, cx| {
    cx.new(|cx| AppearancePage::new(window, cx)).into()
})
.setting();

/// How the app looks: a theme, light or dark, and the photo on Home.
struct AppearancePage {
    /// By the id of the theme.
    previews: HashMap<String, Entity<ThemePreview>>,
    trouble: Option<SharedString>,
    photo: Entity<PhotoOfTheDay>,
}

/// Themes that belong together on the page, in this order.
#[derive(Clone, Copy, PartialEq)]
enum Group {
    Space,
    Nature,
    Holidays,
    Plain,
    /// Somebody at home made them.
    Ours,
}

impl Group {
    const ALL: [(Self, &str); 5] = [
        (Self::Space, "Space"),
        (Self::Nature, "Nature"),
        (Self::Holidays, "Holidays"),
        (Self::Plain, "Plain"),
        (Self::Ours, "Your home's themes"),
    ];

    fn of(theme: &Theme) -> Self {
        // Those that come with the app have a word for an id.
        if theme.id.parse::<uuid::Uuid>().is_ok() {
            return Self::Ours;
        }
        match (&theme.when, &theme.scene) {
            (Some(When::Holiday(_)), _) => Self::Holidays,
            (_, Scene::None) => Self::Plain,
            (_, Scene::Land(_) | Scene::Powder(_)) => Self::Nature,
            _ => Self::Space,
        }
    }
}

/// Space between two themes.
const GAP: f32 = 14.;

impl AppearancePage {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let photo = cx.new(PhotoOfTheDay::new);
        cx.observe(&photo, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<HomeLocation>(|_, cx| cx.notify()).detach();
        cx.observe_global::<HomeThemes>(|this, cx| this.look_again(cx)).detach();
        let mut this = Self { previews: HashMap::new(), trouble: None, photo };
        this.look_again(cx);
        this
    }

    /// Only a theme that has changed gets a new preview.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        let themes = HomeThemes::get(cx).all.clone();
        self.previews.retain(|id, _| themes.iter().any(|theme| theme.id == *id));
        for theme in themes {
            if self.previews.get(&theme.id).is_none_or(|preview| **preview.read(cx).theme() != theme) {
                let theme = Arc::new(theme);
                self.previews.insert(theme.id.clone(), cx.new(|cx| ThemePreview::new(theme, cx)));
            }
        }
        cx.notify();
    }

    fn choose(&mut self, change: impl FnOnce(&mut Choice), cx: &mut Context<Self>) {
        self.trouble = None;
        let mut choice = HomeThemes::get(cx).choice.clone();
        change(&mut choice);
        let this = cx.entity().downgrade();
        let trouble = move |words: String, cx: &mut App| {
            this.update(cx, |this, cx| {
                this.trouble = Some(words.into());
                cx.notify();
            })
            .ok();
        };
        HomeThemes::choose(choice, trouble, cx);
        cx.notify();
    }

    fn tile(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let preview = self.previews.get(&theme.id)?.clone();
        let is_chosen = HomeThemes::get(cx).choice.theme == theme.id;
        let is_worn = worn(cx).id == theme.id;
        let radius = style.metrics.card_radius + px(2.);
        let id = theme.id.clone();
        let choose = cx.listener(move |this, _, _, cx| {
            let id = id.clone();
            this.choose(|choice| choice.theme = id, cx);
        });
        let name = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().min_w_0().truncate().text_strong(&style).child(theme.name.clone()))
            // Another one is on for a while, because of the time of the year.
            .when(is_worn && !is_chosen, |this| {
                this.child(div().flex_none().text_caption(&style).text_color(c.accent_text).child("Now"))
            });
        let picture = div()
            .relative()
            .w_full()
            .h(px(148.))
            .rounded(radius)
            .overflow_hidden()
            .border_1()
            .border_color(c.card_border)
            .child(preview);
        let frame = div()
            .relative()
            .p(px(3.))
            .rounded(radius + px(3.))
            .border_2()
            .border_color(if is_chosen { c.accent } else { c.accent.opacity(0.) })
            .child(picture)
            .when(is_chosen, |this| {
                this.child(
                    div()
                        .absolute()
                        .top(px(10.))
                        .right(px(10.))
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(c.accent)
                        .child(Icon::Check.size(px(13.)).text_color(c.on_accent)),
                )
            });
        let tile = div()
            .id(SharedString::from(format!("theme-{}", theme.id)))
            .role(Role::RadioButton)
            .aria_label(theme.name.clone())
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(4.))
            .cursor_pointer()
            .on_click(choose)
            .child(frame)
            .child(
                div()
                    .px(px(6.))
                    .child(name)
                    .child(div().text_caption(&style).truncate().child(theme.about.clone())),
            );
        Some(tile.into_any_element())
    }

    fn themes(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let room = (page_width(window, cx).as_f32() - 280.).min(PAGE_WIDTH.as_f32());
        let columns = ((room / 250.) as u16).clamp(1, 4);
        let all = HomeThemes::get(cx).all.clone();
        let group = |(group, title): (Group, &'static str)| {
            let tiles: Vec<_> = all
                .iter()
                .filter(|theme| Group::of(theme) == group)
                .filter_map(|theme| self.tile(theme, cx))
                .collect();
            (!tiles.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_body(&style).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().grid().grid_cols(columns).gap(px(GAP)).children(tiles))
                    .into_any_element()
            })
        };
        Group::ALL.into_iter().filter_map(group).collect()
    }

    fn mode(&self, cx: &mut Context<Self>) -> Card {
        const MODES: [Appearance; 4] = [Appearance::System, Appearance::Sky, Appearance::Light, Appearance::Dark];
        let style = cx.style();
        let current = *cx.global::<Appearance>();
        let words = match current {
            Appearance::System => "Follows your system setting.",
            Appearance::Sky => "Light during the day, dark after sunset.",
            Appearance::Light => "Always light.",
            Appearance::Dark => "Always dark.",
        };
        let selected = MODES.iter().position(|mode| *mode == current).unwrap_or(0);
        let pick =
            Segmented::new("mode", &["System", "Sunset to sunrise", "Light", "Dark"], selected, |index, _, cx| {
                look::set_appearance(MODES[index], cx);
            });
        Card::new()
            .flush()
            .child(row(
                Icon::Moon.size(px(24.)).text_color(style.colors.text_secondary),
                "Light or dark",
                words,
                vec![pick.into_any_element()],
                true,
                cx,
            ))
            .children(self.photo_on_home(cx))
    }

    fn photo_on_home(&self, cx: &App) -> Vec<AnyElement> {
        const ROWS: [(Icon, &str, &str); 2] = [
            (
                Icon::Photos,
                "Photo on Home",
                "Only you see your choice. Private photos aren't used unless you select them.",
            ),
            (Icon::Clock, "Change photo", "To skip a photo, select “Not this one” on it."),
        ];
        let color = cx.style().colors.text_secondary;
        PhotoOfTheDay::choices(&self.photo, cx)
            .into_iter()
            .zip(ROWS)
            .map(|(choice, (icon, title, words))| {
                row(icon.size(px(24.)).text_color(color), title, words, vec![choice], false, cx).into_any_element()
            })
            .collect()
    }

    /// Themes that come and go with the year. Nobody gets them without asking for it.
    fn year(&self, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let Themes { all, choice, .. } = HomeThemes::get(cx).clone();
        let front = |icon: Icon| icon.size(px(24.)).text_color(style.colors.text_secondary);
        let latitude = home_place(cx).unwrap_or_else(Place::of_this_computer).latitude;
        let words = if Season::at(ZonedDateTime::now().date(), latitude).is_some() {
            "Winter, Spring, Summer and Autumn, based on your home's location."
        } else {
            "There are no four seasons at your home's location, so your theme stays the same."
        };
        let seasons = cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            this.choose(|choice| choice.seasons = on, cx);
        });
        let holidays = cx.listener(|this, on: &bool, _, cx| {
            let on = *on;
            this.choose(|choice| choice.holidays = on, cx);
        });
        let on_or_off = |on: bool| if on { "On" } else { "Off" };
        let mut card = Card::new()
            .flush()
            .child(row(
                front(Icon::Named("weather")),
                "Seasonal themes",
                words,
                vec![
                    switch("seasons", on_or_off(choice.seasons), choice.seasons, cx, move |on, window, cx| {
                        seasons(&on, window, cx)
                    })
                    .into_any_element(),
                ],
                true,
                cx,
            ))
            .child(row(
                front(Icon::Calendar),
                "Holiday themes",
                "Your theme changes around the holidays you select.",
                vec![
                    switch("holidays", on_or_off(choice.holidays), choice.holidays, cx, move |on, window, cx| {
                        holidays(&on, window, cx)
                    })
                    .into_any_element(),
                ],
                false,
                cx,
            ));
        if choice.holidays {
            let mut themes: Vec<_> = all
                .iter()
                .filter_map(|theme| match &theme.when {
                    Some(When::Holiday(_)) => Some((next(theme, cx), theme)),
                    _ => None,
                })
                .collect();
            themes.sort_by_key(|((from, _), _)| *from);
            let rows = themes.into_iter().map(|((_, words), theme)| self.holiday(theme, words, &choice, cx));
            card = card.child(div().flex().flex_col().pb(px(8.)).children(rows.collect::<Vec<_>>()));
        }
        card
    }

    fn holiday(&self, theme: &Theme, when: SharedString, choice: &Choice, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let is_on = !choice.without.contains(&theme.id);
        let id = theme.id.clone();
        let turn = cx.listener(move |this, on: &bool, _, cx| {
            let (id, on) = (id.clone(), *on);
            this.choose(
                |choice| {
                    choice.without.retain(|without| *without != id);
                    if !on {
                        choice.without.push(id);
                    }
                },
                cx,
            );
        });
        let tick = Tick::new(SharedString::from(format!("holiday-{}", theme.id)), theme.name.clone(), is_on)
            .on_change(move |on, window, cx| turn(&on, window, cx));
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .h(style.metrics.row_height)
            .pl(px(56.))
            .pr(px(16.))
            .child(tick)
            .child(div().flex_1().min_w_0().truncate().child(theme.name.clone()))
            .child(div().text_caption(&style).child(when))
            .into_any_element()
    }

    fn make(&self, cx: &App) -> Card {
        const WORDS: &str = "I'd like a new theme for the app. Ask me what I want to see, then create it and turn it on.";
        Card::new().flush().child(row(
            Icon::Sparkle.size(px(24.)).text_color(cx.style().colors.text_secondary),
            "Create a theme",
            "Describe a place, a season or a color to the assistant. Everyone in your home can use the theme.",
            vec![
                Button::new("make", "Ask the assistant")
                    .on_click(|_, _, cx| hub_chat_ui::ask(WORDS.into(), cx))
                    .into_any_element(),
            ],
            true,
            cx,
        ))
    }
}

/// When a theme is on the next time, to sort by and in words.
fn next(theme: &Theme, cx: &App) -> (Option<Date>, SharedString) {
    let Some(days) = HomeThemes::get(cx).days.iter().find(|days| days.theme == theme.id) else {
        return (None, "No date yet".into());
    };
    let words = if days.from == days.to {
        days.from.strftime("%-d %B").to_string()
    } else {
        let from = if days.from.month() == days.to.month() { "%-d" } else { "%-d %B" };
        format!("{}–{}", days.from.strftime(from), days.to.strftime("%-d %B"))
    };
    (Some(days.from), words.into())
}

impl Render for AppearancePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        page(
            "appearance",
            "Appearance",
            "Your theme is used on all your devices.",
            div()
                .flex()
                .flex_col()
                .gap(px(22.))
                .text_body(&style)
                .child(
                    smooth("trouble")
                        .in_gap(px(22.))
                        .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
                )
                .child(self.mode(cx))
                .children(self.themes(window, cx))
                .child(self.year(cx))
                .child(self.make(cx)),
            cx,
        )
    }
}
