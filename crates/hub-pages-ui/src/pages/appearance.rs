use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Hsla, SharedString, Window, div, linear_color_stop, linear_gradient, px, relative, rgb,
};
use hub_app::{Part, Section, Seen};
use hub_colors::{Accent, Greys};
use hub_ui::{
    AboutEffects, AccentColor, ActiveStyle, AppIcon, Appearance, Card, Choice as Dropdown, Effects, EffectsChoice,
    Icon, IconStyle, Notice, Picked, Pictured, ReadingFont, Segmented, StyledText, Swatch, Swatches, TextSize, Tone,
    Transparency, about_effects, can_see_through_windows, effects_choice, live::Trouble, page, row, row_icon, section,
    smooth, switch,
};

use crate::look::{self, Magnification};

pub const APPEARANCE: Section = Section::new("appearance", "Appearance", Icon::Named("art"), |window, cx| {
    cx.new(|cx| AppearancePage::new(window, cx)).into()
})
.seen(Seen::App)
.setting()
.also("theme, look, colors, display, utseende")
.parts(&[
    Part::of("Dark mode", Icon::Named("art"))
        .titled("Mode")
        .also("night mode, light mode, black background, white background, too bright, mørk modus, nattmodus"),
    Part::of("Icon style", Icon::Named("large-icons")),
    Part::of("Magnification", Icon::Named("zoom-in")).also("dock, larger icons, bigger icons, icons grow, forstørring"),
    Part::of("Accent color", Icon::Named("art")).also("color of the buttons, theme color, farge"),
    Part::of("Window transparency", Icon::Panel).also("see through windows, glass, blur"),
    Part::of("Text size", Icon::Named("text-size")).also(
        "font size, bigger text, larger letters, smaller letters, too small to read, zoom, hard to read, større skrift, skriftstørrelse",
    ),
    Part::of("Reading font", Icon::Named("format")).also("typeface, dyslexia, other letters, skrifttype"),
]);

/// How the app looks: light or dark, how much shows through its windows, and how large text is and in which font.
struct AppearancePage {
    /// The fonts of this computer, as soon as they are known.
    fonts: Vec<SharedString>,
}

impl AppearancePage {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        Trouble::observe(cx, |_, cx| cx.notify()).detach();
        cx.observe_global::<ReadingFont>(|_, cx| cx.notify()).detach();
        cx.observe_global::<AccentColor>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Magnification>(|_, cx| cx.notify()).detach();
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
        Self { fonts: Vec::new() }
    }

    /// Light or dark, each as a small window that looks like it.
    fn mode(&self, cx: &mut Context<Self>) -> Div {
        const MODES: [Appearance; 4] = [Appearance::System, Appearance::Sky, Appearance::Light, Appearance::Dark];
        let selected = MODES.iter().position(|mode| mode == cx.global::<Appearance>());
        let options = [
            ("System", sample(DAY, [false, true], cx)),
            ("Sunset to sunrise", sample(DUSK, [false, true], cx)),
            ("Light", sample(DAY, [false, false], cx)),
            ("Dark", sample(NIGHT, [true, true], cx)),
        ];
        let options = options.map(|(name, sample)| (name.into(), sample.into_any_element())).into();
        let pick = Pictured::new("mode", "Mode", options, selected, |index, _, cx| {
            look::set_appearance(MODES[index], cx);
        });
        let notes = ["Set by your system", "Dark at night", "Always light", "Always dark"];
        section("Mode", "", cx).child(pick.at_least(px(150.)).notes(notes))
    }

    /// The icons of apps, each as a few of them.
    fn icons(&self, cx: &mut Context<Self>) -> Div {
        const STYLES: [(IconStyle, &str); 4] = [
            (IconStyle::Default, "Default"),
            (IconStyle::Dark, "Dark"),
            (IconStyle::Clear, "Clear"),
            (IconStyle::Tinted, "Tinted"),
        ];
        const SAMPLES: [Icon; 3] = [Icon::Named("messages"), Icon::Calendar, Icon::Photos];
        let style = cx.style();
        let selected = STYLES.iter().position(|(style, _)| style == cx.global::<IconStyle>());
        let options = STYLES.map(|(icons, name)| {
            let samples = SAMPLES.map(|icon| AppIcon::new(icon, px(36.)).in_style(icons));
            let row = div().flex().items_center().justify_center().gap(px(8.)).h(px(68.)).rounded(px(8.));
            let [left, right] = if style.dark { NIGHT } else { DAY };
            let sky = linear_gradient(90., linear_color_stop(rgb(left), 0.), linear_color_stop(rgb(right), 1.));
            (name.into(), row.bg(sky).children(samples).into_any_element())
        });
        let pick = Pictured::new("icon-style", "Icon style", options.into(), selected, |index, _, cx| {
            look::set_icon_style(STYLES[index].0, cx);
        });
        let notes = ["Full color", "Color on black", "No color", "Your accent color"];
        let grows = *cx.global::<Magnification>() == Magnification::On;
        let set = |on, _: &mut Window, cx: &mut App| {
            look::set_magnification(if on { Magnification::On } else { Magnification::Off }, cx);
        };
        let grows = row(
            row_icon(Icon::Named("zoom-in"), cx),
            "Magnification",
            "Icons at the bottom of Home get larger under the pointer.",
            vec![switch("magnification", if grows { "On" } else { "Off" }, grows, cx, set).into_any_element()],
            true,
            cx,
        );
        let grows = Card::new().flush().child(grows);
        section("Icon style", "", cx).child(pick.at_least(px(150.)).notes(notes)).child(grows)
    }

    fn windows(&self, window: &Window, cx: &mut Context<Self>) -> Card {
        Card::new().flush().child(self.accent(cx)).children(self.transparency(cx)).child(self.effects(window, cx))
    }

    /// The colors of macOS, and the one that the rest of this computer has.
    fn accent(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const SYSTEM: &str = if cfg!(target_os = "windows") {
            "Same as Windows"
        } else if cfg!(target_os = "macos") {
            "Same as macOS"
        } else {
            "Same as the system"
        };
        let ours = Accent::ALL.map(|accent| (AccentColor::Of(accent), accent.name(), None));
        let system = (AccentColor::System, SYSTEM, Some(Icon::Named("computer")));
        let all: Vec<_> = ours.into_iter().chain([system]).collect();
        let current = *cx.global::<AccentColor>();
        let selected = all.iter().position(|(choice, ..)| *choice == current);
        let name = selected.map_or(SYSTEM, |place| all[place].1);
        let choices: Vec<_> = all.iter().map(|(choice, ..)| *choice).collect();
        let samples =
            all.into_iter().map(|(choice, name, icon)| Swatch { color: choice.sample(cx), name: name.into(), icon });
        let samples = samples.collect();
        let pick = Swatches::new("accent", "Accent color", samples, selected, move |index, _, cx| {
            look::set_accent(choices[index], cx);
        });
        row(
            row_icon(Icon::Named("art"), cx),
            "Accent color",
            format!("{name}. For buttons, links and what's selected."),
            vec![pick.into_any_element()],
            true,
            cx,
        )
    }

    /// What the app leaves out on a computer that can't draw all of it, and why.
    fn effects(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const ALL: [EffectsChoice; 4] = [
            EffectsChoice::Automatic,
            EffectsChoice::Always(Effects::All),
            EffectsChoice::Always(Effects::Reduced),
            EffectsChoice::Always(Effects::Off),
        ];
        let (current, about) = (effects_choice(cx), about_effects(window, cx));
        let words = match current {
            EffectsChoice::Automatic => why(about),
            // Without a graphics card, this is less than somebody has chosen.
            EffectsChoice::Always(Effects::Reduced) if about.now == Effects::Off => why(about),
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
        row(row_icon(Icon::Named("effects"), cx), "Visual effects", words, vec![pick.into_any_element()], false, cx)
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
            Transparency::High => "Pages and sidebars show what's behind the window.",
            Transparency::Medium => "Sidebars show a hint of the colors behind the window.",
            Transparency::Low => "Sidebars show very little of the colors behind the window.",
        };
        let pick = Segmented::new("transparency", &["High", "Medium", "Low", "Off"], selected, |index, _, cx| {
            look::set_transparency(ALL[index], cx);
        });
        Some(row(row_icon(Icon::Panel, cx), "Window transparency", words, vec![pick.into_any_element()], false, cx))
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
                row_icon(Icon::Named("format"), cx),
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
        row(row_icon(Icon::Named("text-size"), cx), "Text size", words, vec![pick.into_any_element()], true, cx)
    }

    /// Why something stands still. Otherwise it looks as if it was broken.
    fn stands_still(&self, cx: &App) -> Option<Notice> {
        if cx.reduce_motion() {
            let words = "Animation effects are turned off in the settings of this computer.";
            return Some(Notice::new(Tone::Info, "Animations are off").text(words));
        }
        let Trouble { title, text } = Trouble::now(cx)?;
        Some(Notice::new(Tone::Caution, title).text(text))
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

/// What is behind the small windows, from the left to the right.
type Sky = [u32; 2];
const DAY: Sky = [0x7db8f0, 0x3f7fd6];
const DUSK: Sky = [0xf3b27a, 0x2b2f63];
const NIGHT: Sky = [0x2f3f78, 0x131a38];

/// A small window in front of the sky. Each half of it can be dark.
fn sample([left, right]: Sky, dark: [bool; 2], cx: &App) -> Div {
    const HIGH: f32 = 84.;
    let accent = cx.style().colors.accent;
    let line = |ink: Hsla, wide: f32| div().h(px(4.)).w(px(wide)).rounded_full().bg(ink);
    let half = |is_dark: bool| {
        // The greys of the app, as they are when nothing shows through.
        let (Greys { window: list, page, .. }, ink) = (Greys::of(is_dark), if is_dark { 0xffffff } else { 0x000000 });
        let (ink, faint) = (Hsla::from(rgb(ink)).opacity(0.5), Hsla::from(rgb(ink)).opacity(0.2));
        let places = div().flex().flex_col().flex_none().w(px(34.)).h_full().gap(px(6.)).p(px(7.)).bg(rgb(list));
        let words = div().flex().flex_col().flex_1().h_full().gap(px(7.)).p(px(9.)).bg(rgb(page));
        let window = div().absolute().inset_0().flex();
        window
            .child(
                places.child(line(accent, 20.)).child(line(faint, 16.)).child(line(faint, 20.)).child(line(faint, 13.)),
            )
            .child(words.child(line(ink, 34.)).child(line(faint, 52.)).child(line(faint, 44.)))
    };
    // Both halves are whole windows, and of the second one only its right part is to be seen.
    let [first, second] = dark;
    let window = div().absolute().left(px(16.)).right(px(16.)).top(px(14.)).bottom(px(-8.));
    let window = window.rounded(px(8.)).overflow_hidden().shadow_md().child(half(first));
    let window = window.when(first != second, |this| {
        let other = div().absolute().top_0().bottom_0().right_0().w_1_2().overflow_hidden();
        let whole = div().absolute().top_0().bottom_0().right_0().w(relative(2.)).child(half(second));
        this.child(other.child(whole))
    });
    let sky = linear_gradient(90., linear_color_stop(rgb(left), 0.), linear_color_stop(rgb(right), 1.));
    div().relative().h(px(HIGH)).rounded(px(8.)).overflow_hidden().bg(sky).child(window)
}

impl Render for AppearancePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        page(
            "appearance",
            "Appearance",
            match cfg!(target_family = "wasm") {
                true => "How the app looks in this browser until you sign out.",
                false => "How the app looks on this computer.",
            },
            div()
                .flex()
                .flex_col()
                .gap(px(22.))
                .text_body(&style)
                .child(smooth("trouble").in_gap(px(22.)).children(self.stands_still(cx)))
                .child(self.mode(cx))
                .child(self.icons(cx))
                .child(self.windows(window, cx))
                .child(self.text(cx)),
            cx,
        )
    }
}
