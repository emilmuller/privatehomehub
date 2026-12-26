//! What can be done on a page in a browser. The comments are read by the AI.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One thing to do on a page. The numbers are the ones in the text of the page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Click(u32),
    /// Replaces what the field says. `enter` presses Enter afterwards.
    Type {
        into: u32,
        text: String,
        #[serde(default)]
        enter: bool,
    },
    Choose {
        from: u32,
        option: String,
    },
    /// Such as Enter, Escape, Tab, ArrowDown, Space, a, 7 or Control+z.
    Press(String),
    Scroll(Way),
    /// To the page before.
    Back,
    /// Seconds, for pages that take a while without showing it.
    Wait(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    Down,
    Up,
    End,
}

/// `use_page`
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct PageUse {
    /// A file in the folder, such as `index.html`, or the address of a program on this computer, such as
    /// `http://localhost:5173`. The page that is open when left out.
    #[serde(default)]
    pub open: Option<String>,
    /// One after another, without a look in between.
    #[serde(default)]
    pub steps: Vec<Step>,
    /// How it is shown from now on.
    #[serde(default)]
    pub device: Option<Device>,
    /// Internet hosts that the page gets something from, such as `api.open-meteo.com`. The person is asked. Places for
    /// fonts and libraries, such as cdn.jsdelivr.net, always work.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Long pages come in parts. 1 when left out. Later you only get what is different, or everything with this.
    #[serde(default)]
    pub part: Option<usize>,
    /// What this is for, in a few words for the person, such as “Trying out the button”.
    #[serde(default)]
    pub purpose: String,
}

/// How large a page is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Device {
    #[default]
    Computer,
    Phone,
}
