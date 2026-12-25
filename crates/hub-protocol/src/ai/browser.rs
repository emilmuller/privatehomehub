//! The page that the AI has open in a browser on the hub, for people who look on and use it with their own hands.

use serde::{Deserialize, Serialize};

/// What somebody does on the page. Places are in pixels of the page. Apps send several together and wait for the hub before
/// they send more, so that everything happens in the order in which it was done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Hand {
    /// The pointer is there now.
    Point {
        at: (f32, f32),
        /// With the button of the mouse held down.
        #[serde(default)]
        drags: bool,
    },
    Press {
        at: (f32, f32),
        is_down: bool,
        /// 2 for the second press of a double click.
        times: u8,
    },
    Scroll {
        at: (f32, f32),
        by: (f32, f32),
    },
    Key {
        /// As browsers call it, such as `Enter` or `a`.
        key: String,
        /// What it writes, if it writes something.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default)]
        held: Held,
        is_down: bool,
    },
    /// Puts a text where the person writes, such as one that they paste.
    Write {
        text: String,
    },
    Open {
        address: String,
    },
    Back,
    Reload,
}

/// Keys that are held down while another one is pressed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    pub alt: bool,
    pub control: bool,
    pub command: bool,
    pub shift: bool,
}
