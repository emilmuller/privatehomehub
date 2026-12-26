//! The microphones, speakers and cameras of this computer, to choose from.

use gpui_kit::SharedString;
use hub_calls::{Choice, Devices, Trouble, cameras, microphones, speakers};
use hub_ui::{Icon, Picked};
use hub_words::or;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Microphone,
    Speakers,
    Camera,
}

impl Part {
    pub const ALL: [Self; 3] = [Self::Microphone, Self::Speakers, Self::Camera];

    pub fn name(self) -> &'static str {
        match self {
            Self::Microphone => "Microphone",
            Self::Speakers => "Speakers",
            Self::Camera => "Camera",
        }
    }

    pub fn icon(self) -> Icon {
        Icon::Named(match self {
            Self::Microphone => "mic-on",
            Self::Speakers => "volume",
            Self::Camera => "video-call",
        })
    }

    /// The one that somebody chose. `None` is whatever the system uses.
    pub fn chosen(self, devices: &Devices) -> Option<&String> {
        match self {
            Self::Microphone => devices.microphone.as_ref(),
            Self::Speakers => devices.speakers.as_ref(),
            Self::Camera => devices.camera.as_ref(),
        }
    }

    pub fn choose(self, id: Option<String>, devices: &mut Devices) {
        match self {
            Self::Microphone => devices.microphone = id,
            Self::Speakers => devices.speakers = id,
            Self::Camera => devices.camera = id,
        }
    }
}

/// Everything that is connected at the moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Connected([Vec<Choice>; 3]);

/// What somebody can choose from. Each option stands for one of the `ids`.
#[derive(Default)]
pub struct Offer {
    pub options: Vec<Picked>,
    pub ids: Vec<Option<String>>,
    /// Nothing if what was chosen is not connected.
    pub chosen: Option<usize>,
}

impl Connected {
    /// Only asks for their names, which turns nothing on. It can take a moment.
    pub fn now() -> Self {
        // The system has no usual camera, so it is the first one.
        let cameras = cameras().into_iter().enumerate();
        let cameras = cameras.map(|(n, camera)| Choice { id: camera.id, name: camera.name, is_usual: n == 0 });
        Self([microphones(), speakers(), cameras.collect()])
    }

    pub fn of(&self, part: Part) -> &[Choice] {
        &self.0[part as usize]
    }

    /// The one that a call would use.
    pub fn in_use(&self, part: Part, devices: &Devices) -> Option<&Choice> {
        let all = self.of(part);
        let chosen = part.chosen(devices).and_then(|id| all.iter().find(|choice| choice.id == *id));
        chosen.or_else(|| all.iter().find(|choice| choice.is_usual)).or(all.first())
    }

    /// Whether somebody chose one that is not there.
    pub fn is_missing(&self, part: Part, devices: &Devices) -> bool {
        part.chosen(devices).is_some_and(|id| self.of(part).iter().all(|choice| choice.id != *id))
    }

    pub fn offer(&self, part: Part, devices: &Devices) -> Offer {
        let all = self.of(part);
        let usual = all.iter().find(|choice| choice.is_usual).filter(|_| part != Part::Camera);
        let usual = usual.map(|usual| (None, Picked::from("System default").note(usual.name.clone())));
        let each = all.iter().map(|choice| (Some(choice.id.clone()), Picked::from(choice.name.clone())));
        let (ids, options): (Vec<_>, Vec<_>) = usual.into_iter().chain(each).unzip();
        let chosen = match part.chosen(devices) {
            None if ids.is_empty() => None,
            None => Some(0),
            chosen => ids.iter().position(|id| id.as_ref() == chosen),
        };
        Offer { options, ids, chosen }
    }
}

pub fn trouble_in_words(trouble: Trouble) -> SharedString {
    let system = if cfg!(windows) { "Windows" } else { "The system" };
    match trouble {
        Trouble::NoMicrophone => "No microphone found".into(),
        Trouble::MicrophoneNotAllowed => format!("{system} is blocking the microphone").into(),
        Trouble::NoSpeakers => "No speakers found".into(),
        Trouble::NoCamera => "No camera found".into(),
        Trouble::CameraBusy => "Can't use the camera. Another app may be using it".into(),
        Trouble::CameraNotAllowed => format!("{system} is blocking the camera").into(),
        Trouble::NoScreen => "Couldn't share your screen. Try again".into(),
        Trouble::NoScreenSound => "Couldn't share computer sound".into(),
        Trouble::NoEffects => {
            "Can't blur or replace your background on this computer. Turn the effect off to use the camera".into()
        }
    }
}

/// The same for all that goes wrong at once, each with the settings of the system that would help. What this computer
/// doesn't have is one sentence, so that it isn't said three times in a row.
pub fn troubles_in_words(troubles: &[Trouble]) -> Vec<(SharedString, Option<&'static str>)> {
    let missing = troubles.iter().filter_map(|trouble| match trouble {
        Trouble::NoCamera => Some("camera"),
        Trouble::NoMicrophone => Some("microphone"),
        Trouble::NoSpeakers => Some("speakers"),
        _ => None,
    });
    let missing = or(missing).map(|names| (format!("No {names} found").into(), None));
    let others = troubles
        .iter()
        .filter(|trouble| !matches!(trouble, Trouble::NoCamera | Trouble::NoMicrophone | Trouble::NoSpeakers))
        .map(|trouble| (trouble_in_words(*trouble), system_settings(*trouble)));
    missing.into_iter().chain(others).collect()
}

/// Where the settings of the system are that somebody has to change.
pub fn system_settings(trouble: Trouble) -> Option<&'static str> {
    match trouble {
        _ if !cfg!(windows) => None,
        Trouble::MicrophoneNotAllowed => Some("ms-settings:privacy-microphone"),
        Trouble::CameraNotAllowed => Some("ms-settings:privacy-webcam"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(name: &str, is_usual: bool) -> Choice {
        Choice { id: name.to_lowercase(), name: name.into(), is_usual }
    }

    #[test]
    fn what_is_missing_is_one_sentence() {
        let all = [Trouble::NoMicrophone, Trouble::CameraBusy, Trouble::NoSpeakers];
        let words: Vec<_> = troubles_in_words(&all).into_iter().map(|(words, _)| words).collect();
        assert_eq!(words, ["No microphone or speakers found".into(), trouble_in_words(Trouble::CameraBusy)]);
        assert_eq!(troubles_in_words(&[Trouble::NoCamera])[0].0, trouble_in_words(Trouble::NoCamera));
    }

    #[test]
    fn says_what_is_in_use_and_what_is_missing() {
        let speakers = vec![choice("Screen", false), choice("Headset", true)];
        let connected = Connected([Vec::new(), speakers, vec![choice("Webcam", true)]]);
        let mut devices = Devices::default();
        let name = |devices: &Devices| connected.in_use(Part::Speakers, devices).map(|choice| choice.name.clone());
        assert_eq!(name(&devices).as_deref(), Some("Headset"));
        assert_eq!(
            connected.offer(Part::Speakers, &devices).ids,
            [None, Some("screen".into()), Some("headset".into())]
        );
        assert_eq!(connected.offer(Part::Speakers, &devices).chosen, Some(0));

        Part::Speakers.choose(Some("screen".into()), &mut devices);
        assert_eq!(name(&devices).as_deref(), Some("Screen"));
        assert_eq!(connected.offer(Part::Speakers, &devices).chosen, Some(1));

        Part::Speakers.choose(Some("earbuds".into()), &mut devices);
        assert!(connected.is_missing(Part::Speakers, &devices));
        assert_eq!(name(&devices).as_deref(), Some("Headset"));
        assert_eq!(connected.offer(Part::Speakers, &devices).chosen, None);

        assert_eq!(connected.offer(Part::Camera, &devices).ids, [Some("webcam".into())]);
        assert_eq!(connected.offer(Part::Microphone, &devices).chosen, None);
    }
}
