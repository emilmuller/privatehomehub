//! There are no calls in the browser yet, and the microphone and the speakers belong to them. So nobody is offered a call
//! or the microphone here, and whoever wants to hear a voice message finds out that they need the app for it.

use std::convert::Infallible;

use gpui_kit::prelude::*;
use gpui_kit::{App, Empty, Entity, Hsla, Window};
use hub_client::{Chats, messenger::ChatView};
use uuid::Uuid;

/// Whether somebody can record a voice message.
pub const CAN_RECORD: bool = false;

pub struct Calls(Infallible);

impl Calls {
    pub fn listen(_: Chats, _: &mut App) -> Option<Entity<Self>> {
        None
    }

    pub fn everywhere(&self, _: &App) -> Vec<(Uuid, usize)> {
        match self.0 {}
    }
}

/// The call that goes on in a chat.
pub struct Going {
    pub people: usize,
    pub video: bool,
    pub is_here: bool,
}

pub fn going(_: Uuid, _: &App) -> Option<Going> {
    None
}

pub fn green() -> Hsla {
    gpui_kit::green()
}

pub fn can_call(_: &ChatView, _: &App) -> bool {
    false
}

pub fn can_meet(_: &ChatView, _: &App) -> bool {
    false
}

pub fn call(_: Uuid, _: bool, _: &mut App) {}

pub fn meet(_: Uuid, _: bool, _: &mut App) {}

#[derive(IntoElement)]
pub struct MeetingLink;

impl MeetingLink {
    pub fn new(_: &ChatView) -> Self {
        Self
    }
}

impl RenderOnce for MeetingLink {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        Empty
    }
}

pub mod voice {
    use std::{convert::Infallible, sync::Arc};

    use gpui_kit::SharedString;
    use tokio::sync::watch;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Trouble;

    pub fn trouble_in_words(_: Trouble) -> SharedString {
        "Voice messages aren't available in a browser yet. Open the chat in the app.".into()
    }

    pub fn system_settings(_: Trouble) -> Option<&'static str> {
        None
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    #[expect(dead_code, reason = "a browser never begins one")]
    pub enum Recording {
        Starting,
        On { seconds: f32, level: f32 },
        Full,
        Failed(Trouble),
    }

    pub struct VoiceMessage {
        pub file: Vec<u8>,
        pub seconds: f32,
        pub waves: Vec<u8>,
    }

    pub struct Recorder(watch::Sender<Recording>);

    pub fn record() -> Recorder {
        Recorder(watch::Sender::new(Recording::Failed(Trouble)))
    }

    impl Recorder {
        pub fn now(&self) -> watch::Receiver<Recording> {
            let mut now = self.0.subscribe();
            now.mark_changed();
            now
        }

        pub async fn finish(self) -> Option<VoiceMessage> {
            None
        }
    }

    /// Nobody can open one.
    pub struct VoiceFile(Infallible);

    impl VoiceFile {
        pub fn open(_: Vec<u8>) -> Option<Self> {
            None
        }

        pub fn seconds(&self) -> f32 {
            match self.0 {}
        }

        pub fn waves(&self) -> Vec<u8> {
            match self.0 {}
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    #[expect(dead_code, reason = "a browser never begins one")]
    pub enum Playing {
        At(f32),
        Over(Option<Trouble>),
    }

    pub struct VoicePlayer(Infallible);

    impl VoicePlayer {
        pub fn now(&self) -> watch::Receiver<Playing> {
            match self.0 {}
        }
    }

    pub fn play(file: Arc<VoiceFile>, _: f32, _: f32) -> VoicePlayer {
        match file.0 {}
    }
}
