//! What the app takes over from the system it runs on, so that it looks at home there: the accent colour that somebody
//! chose, the material behind windows, and whether things move.

use gpui_kit::{App, BorrowAppContext, Global, Hsla, Window};

use crate::{
    colors::{legible, rgb},
    style::{Platform, worn},
};

/// The two shades of an accent that an app needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shades {
    pub fill: Hsla,
    pub text: Hsla,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Accent {
    pub light: Shades,
    pub dark: Shades,
}

impl Accent {
    /// For systems that have one colour for light and dark.
    pub fn from_one(color: Hsla) -> Self {
        let (white, night) = (rgb(0xffffff), rgb(0x202020));
        // A bright yellow gets black letters. Everything else gets white ones, if it takes little to get there.
        let deep = legible(color, white, 4.5);
        let fill = if color.l - deep.l < 0.2 { deep } else { color };
        let bright = legible(color, night, 5.);
        Self { light: Shades { fill, text: deep }, dark: Shades { fill: bright, text: legible(color, night, 7.) } }
    }
}

/// What the system said last.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct System {
    pub accent: Accent,
    /// Whether windows get the material of the system behind them.
    pub material: bool,
    /// Whether things may be seen through. People can turn that off.
    pub transparency: bool,
    /// How many times as large as usual text should be.
    pub text: f32,
}

impl Global for System {}

impl System {
    fn usual(platform: Platform) -> Self {
        let accent = match platform {
            Platform::Windows => 0x0078d4,
            Platform::MacOs => 0x007aff,
            Platform::Gnome => 0x3584e4,
        };
        Self { accent: Accent::from_one(rgb(accent)), material: false, transparency: true, text: 1. }
    }
}

/// Asks now, and listens from then on.
pub(crate) fn init(platform: Platform, cx: &mut App) {
    cx.set_global(System::usual(platform));
    #[cfg(target_os = "windows")]
    windows_11::follow(cx);
    #[cfg(target_os = "macos")]
    macos::follow(cx);
    #[cfg(target_os = "linux")]
    portal::follow(cx);
}

/// Other colours need another style, which every window makes sure of when it hears about this.
fn learn(system: System, cx: &mut App) {
    if *cx.global::<System>() != system {
        cx.update_global::<System, _>(|current, _| *current = system);
    }
}

/// Whether the system shows its material wherever a window draws nothing. A theme with colours of its own does without,
/// because the material has those of the desktop.
pub fn has_material(cx: &App) -> bool {
    cx.global::<System>().material && worn(cx).tones.is_none()
}

/// Whether things may be seen through. People can turn that off for their whole system.
pub(crate) fn lets_through(cx: &App) -> bool {
    cx.global::<System>().transparency
}

/// Puts the material of the system behind a window, and tells the system whether the window is dark. Its shadow, its
/// edge and its material depend on that.
pub(crate) fn dress(dark: bool, window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "windows")]
    {
        use gpui_kit::WindowBackgroundAppearance::{MicaAltBackdrop, Opaque};

        // Something that floats on the screen without a frame stays as it is.
        if crate::window::floats(window, cx) {
            return;
        }
        let material = has_material(cx);
        window.set_background_appearance(if material { MicaAltBackdrop } else { Opaque });
        crate::window::paint_root(!material, window, cx);
        windows_11::darken(dark, window);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (dark, window, cx);
}

/// Whether the system is set to show animations.
pub(crate) fn wants_motion() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_11::wants_motion()
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

#[cfg(target_os = "windows")]
mod windows_11 {
    use futures::{StreamExt, channel::mpsc};
    use gpui_kit::{App, Global, Hsla, Rgba, Window};
    use windows::{
        Foundation::{Metadata::ApiInformation, TypedEventHandler},
        UI::ViewManagement::{UIColorType, UISettings},
        core::HSTRING,
    };

    use super::{Accent, Shades, System, learn};

    /// Windows stops telling once this is gone.
    struct Settings(#[expect(dead_code, reason = "kept alive")] UISettings);

    impl Global for Settings {}

    pub fn follow(cx: &mut App) {
        match ask() {
            Ok(system) => learn(system, cx),
            Err(error) => tracing::warn!(%error, "Windows does not say which colours it has"),
        }
        let (tell, mut told) = mpsc::unbounded();
        let listen = || {
            let settings = UISettings::new()?;
            let (other, larger) = (tell.clone(), tell.clone());
            settings.ColorValuesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = tell.unbounded_send(());
                Ok(())
            }))?;
            settings.AdvancedEffectsEnabledChanged(&TypedEventHandler::new(move |_, _| {
                let _ = other.unbounded_send(());
                Ok(())
            }))?;
            settings.TextScaleFactorChanged(&TypedEventHandler::new(move |_, _| {
                let _ = larger.unbounded_send(());
                Ok(())
            }))?;
            windows::core::Result::Ok(settings)
        };
        match listen() {
            Ok(settings) => cx.set_global(Settings(settings)),
            Err(error) => tracing::warn!(%error, "Windows does not tell when its colours change"),
        }
        cx.spawn(async move |cx| {
            while told.next().await.is_some() {
                if let Ok(system) = ask() {
                    cx.update(|cx| learn(system, cx));
                }
            }
        })
        .detach();
    }

    /// The same shades that the controls of Windows 11 use.
    fn ask() -> windows::core::Result<System> {
        let settings = UISettings::new()?;
        let color = |kind| {
            let color = settings.GetColorValue(kind)?;
            let part = |value: u8| f32::from(value) / 255.;
            windows::core::Result::Ok(Hsla::from(Rgba { r: part(color.R), g: part(color.G), b: part(color.B), a: 1. }))
        };
        let light = Shades { fill: color(UIColorType::AccentDark1)?, text: color(UIColorType::AccentDark2)? };
        let dark = Shades { fill: color(UIColorType::AccentLight2)?, text: color(UIColorType::AccentLight3)? };
        // The material came with version 22H2 of Windows 11, and people can turn it off.
        let is_new =
            ApiInformation::IsApiContractPresentByMajor(&HSTRING::from("Windows.Foundation.UniversalApiContract"), 15)?;
        let transparency = settings.AdvancedEffectsEnabled()?;
        let text = settings.TextScaleFactor()? as f32;
        Ok(System { accent: Accent { light, dark }, material: is_new && transparency, transparency, text })
    }

    pub fn wants_motion() -> bool {
        UISettings::new().and_then(|settings| settings.AnimationsEnabled()).unwrap_or(true)
    }

    pub fn darken(dark: bool, window: &Window) {
        use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

        let Some(handle) = crate::window::native(window) else { return };
        let value = i32::from(dark);
        // SAFETY: the window is open for as long as it is borrowed, and Windows only reads the number during the call.
        #[allow(unsafe_code)]
        let done = unsafe {
            DwmSetWindowAttribute(
                handle,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const value).cast(),
                size_of_val(&value) as u32,
            )
        };
        if let Err(error) = done {
            tracing::warn!(%error, "a window keeps the light of the system");
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::time::Duration;

    use gpui_kit::App;

    use super::{Accent, System, learn};
    use crate::colors::rgb;

    /// There is no signal without the frameworks of the system, and asking costs next to nothing.
    const AGAIN: Duration = Duration::from_secs(5);

    pub fn follow(cx: &mut App) {
        cx.spawn(async move |cx| {
            loop {
                let color = cx.background_executor().spawn(async { ask() }).await;
                cx.update(|cx| learn(System { accent: Accent::from_one(rgb(color)), ..*cx.global::<System>() }, cx));
                cx.background_executor().timer(AGAIN).await;
            }
        })
        .detach();
    }

    /// The number that the system keeps for each colour in its settings. None means blue, or all of them.
    fn ask() -> u32 {
        let answer = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleAccentColor"]).output();
        let number = answer.ok().and_then(|answer| String::from_utf8(answer.stdout).ok()?.trim().parse::<i32>().ok());
        match number {
            Some(-1) => 0x8c8c8c,
            Some(0) => 0xff5257,
            Some(1) => 0xf7821b,
            Some(2) => 0xffc600,
            Some(3) => 0x62ba46,
            Some(5) => 0xa550a7,
            Some(6) => 0xf74f9e,
            _ => 0x007aff,
        }
    }
}

#[cfg(target_os = "linux")]
mod portal {
    use std::pin::pin;

    use ashpd::desktop::{Color, settings::Settings};
    use futures::StreamExt;
    use gpui_kit::{App, AsyncApp, Hsla, Rgba};

    use super::{Accent, System, learn};

    /// How large GNOME shows text. Others that know it answer to the same name.
    const TEXT: [&str; 2] = ["org.gnome.desktop.interface", "text-scaling-factor"];

    /// GNOME, KDE and others answer here.
    pub fn follow(cx: &mut App) {
        cx.spawn(async move |cx| {
            if let Err(error) = listen(cx).await {
                tracing::debug!(%error, "this desktop has no accent colour");
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            if let Err(error) = listen_for_text(cx).await {
                tracing::debug!(%error, "this desktop does not say how large text is");
            }
        })
        .detach();
    }

    async fn listen_for_text(cx: &mut AsyncApp) -> ashpd::Result<()> {
        let settings = Settings::new().await?;
        let [group, key] = TEXT;
        let mut changes = pin!(settings.receive_setting_changed_with_args::<f64>(group, key).await?);
        let take = |scale: f64| {
            cx.update(|cx| learn(System { text: scale as f32, ..*cx.global::<System>() }, cx));
        };
        take(settings.read(group, key).await?);
        while let Some(scale) = changes.next().await {
            if let Ok(scale) = scale {
                take(scale);
            }
        }
        Ok(())
    }

    async fn listen(cx: &mut AsyncApp) -> ashpd::Result<()> {
        let settings = Settings::new().await?;
        let mut changes = settings.receive_accent_color_changed().await?;
        take(settings.accent_color().await?, cx);
        while let Some(color) = changes.next().await {
            take(color, cx);
        }
        Ok(())
    }

    fn take(color: Color, cx: &mut AsyncApp) {
        let parts = [color.red(), color.green(), color.blue()];
        // Anything else means that nobody chose one.
        if !parts.iter().all(|part| (0.0..=1.0).contains(part)) {
            return;
        }
        let [r, g, b] = parts.map(|part| part as f32);
        let accent = Accent::from_one(Hsla::from(Rgba { r, g, b, a: 1. }));
        cx.update(|cx| learn(System { accent, ..*cx.global::<System>() }, cx));
    }
}
