use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Role, SharedString, Window, div, px};
use hub_app::{For, HomeLocation, HomeThemes, Part, Section, awaited, on_awaited};
use hub_themes::{Choice, Season, Theme, When, themes};
use hub_ui::{
    AboutEffects, ActiveStyle, Appearance, Button, Card, Choice as Dropdown, Effects, EffectsChoice, Icon, Notice,
    PAGE_WIDTH, Picked, Pictured, Place, ReadingFont, Segmented, StyledText, TextSize, ThemePreview, Tick, Tone,
    Transparency, about_effects, can_see_through_windows, effects_choice, has_scene, home_place, live::Trouble, page,
    page_width, row, smooth, switch, worn,
};
use jiff::ZonedDateTime;

use crate::look;

pub const APPEARANCE: Section = Section::new("appearance", "Appearance", Icon::Named("art"), |window, cx| {
    cx.new(|cx| AppearancePage::new(window, cx)).into()
})
.setting()
.parts(&[
    Part::of("Dark mode", Icon::Named("art")).titled("Mode"),
    Part::of("Window transparency", Icon::Named("art")),
    Part::of("Text size", Icon::Named("text-size")),
    Part::of("Reading font", Icon::Named("format")),
    Part::of("Seasonal themes", Icon::Named("art")),
    Part::of("Holiday themes", Icon::Named("art")),
]);

/// How the app looks: a theme, light or dark, and how large text is and in which font.
struct AppearancePage {
    /// The fonts of this computer, as soon as they are known.
    fonts: Vec<SharedString>,
    previews: Vec<(&'static Theme, Entity<ThemePreview>)>,
    trouble: Option<SharedString>,
}

/// Space between two themes.
const GAP: f32 = 12.;

impl AppearancePage {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_global::<HomeLocation>(|_, cx| cx.notify()).detach();
        cx.observe_global::<HomeThemes>(|_, cx| cx.notify()).detach();
        Trouble::observe(cx, |_, cx| cx.notify()).detach();
        cx.observe_global::<ReadingFont>(|_, cx| cx.notify()).detach();
        on_awaited(cx);
        let system = cx.text_system().clone();
        let fonts = cx.background_spawn(async move { ReadingFont::installed(&system) });
        cx.spawn(async move |this, cx| {
            let fonts = fonts.await;
            this.update(cx, |this, cx| {
                this.fonts = fonts;
                cx.notify();
            })
            .ok();
        })
        .detach();
        let previews = themes().iter().map(|theme| (theme, cx.new(|cx| ThemePreview::new(theme, cx)))).collect();
        Self { fonts: Vec::new(), previews, trouble: None }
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

    fn tile(
        &self,
        theme: &'static Theme,
        preview: &Entity<ThemePreview>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let is_chosen = HomeThemes::get(cx).choice.theme == theme.id;
        let is_worn = worn(cx).id == theme.id;
        let radius = style.metrics.card_radius + px(2.);
        let choose = cx.listener(|this, _, _, cx| this.choose(|choice| choice.theme = theme.id.to_owned(), cx));
        let name = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().min_w_0().truncate().text_strong(&style).child(theme.name))
            // Another one is on for a while, because of the time of the year.
            .when(is_worn && !is_chosen, |this| {
                this.child(div().flex_none().text_caption(&style).text_color(c.accent_text).child("Now"))
            });
        let picture = div()
            .relative()
            .w_full()
            .h(px(124.))
            .rounded(radius)
            .overflow_hidden()
            .border_1()
            .border_color(c.card_border)
            .child(preview.clone());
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
        let about = match awaited(For::Background(theme.id), cx) {
            Some(awaited) => div().text_caption(&style).child(awaited.short),
            None => div().text_caption(&style).truncate().child(theme.about),
        };
        div()
            .id(SharedString::from(format!("theme-{}", theme.id)))
            .role(Role::RadioButton)
            .aria_label(theme.name)
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(4.))
            .cursor_pointer()
            .on_click(choose)
            .child(frame)
            .child(div().px(px(6.)).child(name).child(about))
    }

    fn themes(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Next to the edges of the page there is some space.
        let room = (page_width(window, cx).as_f32() - 56.).min(PAGE_WIDTH.as_f32());
        let columns = ((room / 220.) as u16).clamp(1, 3);
        let tiles: Vec<_> = self.previews.iter().map(|(theme, preview)| self.tile(theme, preview, cx)).collect();
        div().grid().grid_cols(columns).gap(px(GAP)).children(tiles)
    }

    fn mode(&self, window: &Window, cx: &mut Context<Self>) -> Card {
        const MODES: [Appearance; 4] = [Appearance::System, Appearance::Sky, Appearance::Light, Appearance::Dark];
        let style = cx.style();
        let current = *cx.global::<Appearance>();
        let means = |mode: Appearance| match mode {
            Appearance::System => "Follows your system setting.",
            Appearance::Sky => "Light during the day, dark after sunset.",
            Appearance::Light => "Always light.",
            Appearance::Dark => "Always dark.",
        };
        let selected = MODES.iter().position(|mode| *mode == current).unwrap_or(0);
        let pick =
            Segmented::new("mode", &["System", "Sunset to sunrise", "Light", "Dark"], selected, |index, _, cx| {
                look::set_appearance(MODES[index], cx);
            })
            .notes(MODES.map(means));
        Card::new()
            .flush()
            .child(row(
                Icon::Moon.size(px(24.)).text_color(style.colors.text_secondary),
                "Mode",
                means(current),
                vec![pick.into_any_element()],
                true,
                cx,
            ))
            .children(self.transparency(cx))
            .children(self.takes_over(cx))
            .child(self.effects(window, cx))
    }

    /// What the app leaves out on a computer that can't draw all of it, and why.
    fn effects(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const ALL: [EffectsChoice; 4] = [
            EffectsChoice::Automatic,
            EffectsChoice::Always(Effects::All),
            EffectsChoice::Always(Effects::Reduced),
            EffectsChoice::Always(Effects::Off),
        ];
        let current = effects_choice(cx);
        let words = match current {
            EffectsChoice::Automatic => why(about_effects(window, cx)),
            EffectsChoice::Always(Effects::All) => "Transparency, blur and moving backgrounds.".into(),
            EffectsChoice::Always(Effects::Reduced) => {
                "Simpler transparency, and moving backgrounds with less detail.".into()
            }
            EffectsChoice::Always(Effects::Off) => "No transparency or blur, and backgrounds don't move.".into(),
        };
        let selected = ALL.iter().position(|choice| *choice == current).unwrap_or(0);
        let pick = Segmented::new("effects", &["Automatic", "All", "Reduced", "Off"], selected, |index, _, cx| {
            look::set_effects(ALL[index], cx);
        });
        row(
            Icon::Named("effects").size(px(24.)).text_color(cx.style().colors.text_secondary),
            "Visual effects",
            words,
            vec![pick.into_any_element()],
            false,
            cx,
        )
    }

    /// How much of the desktop shows through windows.
    fn transparency(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        const ALL: [Transparency; 4] = [Transparency::High, Transparency::Medium, Transparency::Low, Transparency::Off];
        if !can_see_through_windows() {
            return None;
        }
        let current = *cx.global::<Transparency>();
        let selected = ALL.iter().position(|much| *much == current).unwrap_or(1);
        let words = match current {
            _ if !hub_ui::lets_through(cx) => "Transparency effects are turned off in the settings of this computer.",
            Transparency::Off => "Windows have a solid background.",
            Transparency::High => "Pages and side lists show what's behind the window.",
            Transparency::Medium => "Side lists show a hint of the colors behind the window.",
            Transparency::Low => "Side lists show very little of the colors behind the window.",
        };
        let pick = Segmented::new("transparency", &["High", "Medium", "Low", "Off"], selected, |index, _, cx| {
            look::set_transparency(ALL[index], cx);
        });
        Some(row(
            Icon::Named("art").size(px(24.)).text_color(cx.style().colors.text_secondary),
            "Window transparency",
            words,
            vec![pick.into_any_element()],
            false,
            cx,
        ))
    }

    fn text(&self, cx: &mut Context<Self>) -> Card {
        let chosen = cx.global::<ReadingFont>().clone();
        let on = chosen.everywhere;
        let everywhere = chosen.name.is_some().then(|| {
            let set = move |on, _: &mut Window, cx: &mut App| {
                look::set_reading_font(ReadingFont { everywhere: on, ..cx.global::<ReadingFont>().clone() }, cx);
            };
            row(
                div().w(px(24.)),
                "Use for all text",
                "Also changes buttons, lists and settings.",
                vec![switch("everywhere", if on { "On" } else { "Off" }, on, cx, set).into_any_element()],
                false,
                cx,
            )
        });
        Card::new().flush().child(self.size_of_text(cx)).child(self.reading_font(&chosen, cx)).children(everywhere)
    }

    /// Each font as a piece of text in it, and all others of this computer in a list.
    fn reading_font(&self, chosen: &ReadingFont, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let set = |name: Option<SharedString>, cx: &mut App| {
            // Whoever goes back to the font of the app starts over.
            let everywhere = name.is_some() && cx.global::<ReadingFont>().everywhere;
            look::set_reading_font(ReadingFont { name, everywhere }, cx);
        };
        // Its longer name takes two lines, and the samples would no longer be equally high.
        let own = ReadingFont::OWN.map(|(name, _)| (SharedString::from(name), name.trim_end_matches(" Next")));
        let samples = [(style.own_font.clone(), "Standard")].into_iter().chain(own).map(|(font, name)| {
            let letters = style.reading_in(&font, cx);
            let sample = div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(14.))
                .py(px(12.))
                .rounded(px(8.))
                .bg(style.colors.subtle_hover)
                .text_reading(&style)
                .letters(letters)
                .child(div().heading(&style, letters.size * 1.8).font_family(font.clone()).child("Aa"))
                .child(div().font_family(font).child("We could go on Saturday if it stays dry."));
            (SharedString::from(name), sample.into_any_element())
        });
        let is_own = |name: &SharedString| ReadingFont::OWN.iter().position(|(own, _)| *own == name.as_ref());
        let selected = chosen.name.as_ref().map_or(Some(0), |name| is_own(name).map(|place| place + 1));
        let tiles = Pictured::new("reading-font", "Reading font", samples.collect(), selected, move |index, _, cx| {
            set(index.checked_sub(1).map(|place| ReadingFont::OWN[place].0.into()), cx);
        })
        .notes(["Same as the rest of the app"].into_iter().chain(ReadingFont::OWN.map(|(_, about)| about)));
        let others = (!self.fonts.is_empty()).then(|| {
            let fonts = self.fonts.clone();
            let place = chosen.name.as_ref().and_then(|name| fonts.iter().position(|font| font == name));
            let options = fonts.iter().map(|name| Picked::from(name.clone()).font(name.clone())).collect();
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .child(div().text_body(&style).child("Installed fonts"))
                .child(
                    Dropdown::new("installed-fonts", options, place)
                        .placeholder("Choose a font")
                        .width(px(260.))
                        .on_pick(move |index, _, cx| set(fonts.get(index).cloned(), cx)),
                )
        });
        div()
            .child(row(
                Icon::Named("format").size(px(24.)).text_color(style.colors.text_secondary),
                "Reading font",
                "For messages, emails, the assistant, posts and documents. Which font is easiest to read is different for \
                 everyone, so try more than one.",
                Vec::new(),
                false,
                cx,
            ))
            .child(div().flex().flex_col().gap(px(14.)).pl(px(56.)).pr(px(16.)).pb(px(16.)).child(tiles).children(others))
    }

    fn size_of_text(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        /// In percent, after the one of the system.
        const SIZES: [u16; 4] = [100, 115, 130, 150];
        let current = *cx.global::<TextSize>();
        let selected = SIZES.iter().position(|size| TextSize::percent(*size) == current).map_or(0, |place| place + 1);
        let words = if selected == 0 { "Follows your system setting." } else { "Only for you, on this computer." };
        let pick =
            Segmented::new("text-size", &["System", "100%", "115%", "130%", "150%"], selected, |index, _, cx| {
                let size = index.checked_sub(1).map_or(TextSize::SYSTEM, |place| TextSize::percent(SIZES[place]));
                look::set_text_size(size, cx);
            });
        row(
            Icon::Named("text-size").size(px(24.)).text_color(cx.style().colors.text_secondary),
            "Text size",
            words,
            vec![pick.into_any_element()],
            true,
            cx,
        )
    }

    /// Whoever chooses a theme wants to know why they see another one.
    fn takes_over(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let on = worn(cx);
        let year = HomeThemes::get(cx);
        if on.id == year.choice.theme {
            return None;
        }
        let (icon, words) = match on.when? {
            When::Holiday(_) => {
                let last = year.days.iter().find(|days| days.theme == on.id)?.to.strftime("%-d %B");
                (Icon::Calendar, format!("Holiday themes are turned on. It changes back after {last}."))
            }
            When::Season(_) => (Icon::Named("weather"), "Seasonal themes are turned on.".to_owned()),
        };
        let turn_off = cx.listener(move |this, _, _, cx| {
            this.choose(
                |choice| match on.when {
                    Some(When::Holiday(_)) => choice.holidays = false,
                    _ => choice.seasons = false,
                },
                cx,
            );
        });
        Some(row(
            icon.size(px(24.)).text_color(cx.style().colors.text_secondary),
            format!("Current theme: {}", on.name),
            words,
            vec![Button::new("turn-off", "Turn off").on_click(turn_off).into_any_element()],
            false,
            cx,
        ))
    }

    /// Why the background stands still, or is not there. Otherwise it looks as if the theme was broken.
    fn stands_still(&self, window: &Window, cx: &App) -> Option<Notice> {
        if !has_scene(cx) {
            return None;
        }
        if cx.reduce_motion() {
            let words = "Animation effects are turned off in the settings of this computer.";
            return Some(Notice::new(Tone::Info, "The background isn't moving").text(words));
        }
        if let Some(Trouble { title, text }) = Trouble::now(cx) {
            return Some(Notice::new(Tone::Caution, title).text(text));
        }
        let is_off = about_effects(window, cx).now == Effects::Off;
        is_off.then(|| Notice::new(Tone::Info, "The background isn't moving").text("Visual effects are off."))
    }

    /// Themes that come and go with the year. Nobody gets them without asking for it.
    fn year(&self, cx: &mut Context<Self>) -> Card {
        let style = cx.style();
        let choice = HomeThemes::get(cx).choice.clone();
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
            let themes = themes().iter().filter(|theme| matches!(theme.when, Some(When::Holiday(_))));
            let rows: Vec<_> = themes.map(|theme| self.holiday(theme, &choice, cx)).collect();
            card = card.child(div().flex().flex_col().pb(px(8.)).children(rows));
        }
        card
    }

    fn holiday(&self, theme: &'static Theme, choice: &Choice, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let is_on = !choice.without.iter().any(|without| without == theme.id);
        let turn = cx.listener(|this, on: &bool, _, cx| {
            this.choose(
                |choice| {
                    choice.without.retain(|without| without != theme.id);
                    if !on {
                        choice.without.push(theme.id.to_owned());
                    }
                },
                cx,
            );
        });
        let tick = Tick::new(SharedString::from(format!("holiday-{}", theme.id)), theme.name, is_on)
            .on_change(move |on, window, cx| turn(&on, window, cx));
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .h(style.metrics.row_height)
            .pl(px(56.))
            .pr(px(16.))
            .child(tick)
            .child(div().flex_1().min_w_0().truncate().child(theme.name))
            .child(div().text_caption(&style).child(next(theme, cx)))
            .into_any_element()
    }
}

/// Why there are this many effects. The numbers are there so that nobody has to wonder whether it is their computer.
fn why(about: AboutEffects) -> SharedString {
    let AboutEffects { now, card, took } = about;
    let Some(card) = card else {
        return match now {
            Effects::Off => "Off, because this computer has no graphics card that the app can use.".into(),
            _ => "All effects are on.".into(),
        };
    };
    let in_ms = |time: std::time::Duration| match time.as_secs_f32() * 1000. {
        short if short < 10. => format!("{short:.1} ms"),
        long => format!("{long:.0} ms"),
    };
    match (now, took) {
        (Effects::All, None) => "All effects are on.".into(),
        (Effects::All, Some((took, _))) => {
            format!("All effects are on. {card} draws a window in {}.", in_ms(took)).into()
        }
        (Effects::Reduced | Effects::Off, took) => {
            let now = if now == Effects::Off { "Off" } else { "Reduced" };
            let (took, budget) = took.unwrap_or_default();
            let (took, budget) = (in_ms(took), in_ms(budget));
            format!("{now}, because {card} took {took} to draw a window. Smooth animations need less than {budget}.")
                .into()
        }
    }
}

/// When a theme is on the next time.
fn next(theme: &Theme, cx: &App) -> SharedString {
    let Some(days) = HomeThemes::get(cx).days.iter().find(|days| days.theme == theme.id) else { return "".into() };
    let from = if days.from.month() == days.to.month() { "%-d" } else { "%-d %B" };
    format!("{}\u{2013}{}", days.from.strftime(from), days.to.strftime("%-d %B")).into()
}

impl Render for AppearancePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        page(
            "appearance",
            "Appearance",
            "Your theme is used on all your devices. Only you see it.",
            div()
                .flex()
                .flex_col()
                .gap(px(22.))
                .text_body(&style)
                .child(
                    smooth("trouble")
                        .in_gap(px(22.))
                        .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
                        .children(self.stands_still(window, cx)),
                )
                .child(self.mode(window, cx))
                .child(self.text(cx))
                .child(self.themes(window, cx))
                .child(self.year(cx)),
            cx,
        )
    }
}
