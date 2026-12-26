//! What a program is for. It says so itself, in what it defines, and the hub writes that down with every version. So
//! nobody has to run all of them to find out which ones belong into the menu or to an event.

use hub_protocol::customize::is_spot;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::elements::Element;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brings {
    /// `view`: a page of its own.
    pub page: bool,
    /// `glance`: a line on Home.
    pub glance: bool,
    /// `calendar`: something for the calendar.
    pub calendar: bool,
    /// `plan` among its actions: people can add something to that calendar right there.
    pub plans: bool,
    /// `notices`: something for the overview of the day.
    pub notices: bool,
    /// `widget`: something for the desktop, or several things if there is `widgets` as well.
    pub widget: bool,
    /// `adds`: the pages, and the places in them, that it adds something to.
    pub adds: Vec<String>,
    /// `replaces`: the page of the apps that it stands in for.
    pub replaces: Option<String>,
    /// `rules`: what it puts right in the background.
    pub rules: Option<Rules>,
    /// `everything`: what a private one is called that also shows what others with its name have.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub everything: Option<String>,
    /// `draw`: it is an element for other programs, and has none of the above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element: Option<Element>,
    /// It is a copy of what another home has made, and this is its name among the [guests](crate::Guest). The hub writes
    /// that down, whatever the program says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_on: Option<Uuid>,
}

/// When the hub runs the function that puts things right. It also does so when it starts and when the program is new.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    /// Tables. It runs when something in one of them has changed.
    #[serde(default)]
    pub when: Vec<String>,
    #[serde(default)]
    pub every: Option<Every>,
}

/// One of the widgets that a program has, as it says itself.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Offered {
    pub id: String,
    /// What the screen is called if it says nothing. The same goes for the next two.
    pub name: Option<String>,
    pub icon: Option<String>,
    pub about: Option<String>,
    /// See [`hub_protocol::screens::Widget::open`].
    pub open: Map<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Every {
    Minute,
    Hour,
    /// Right after midnight at home.
    Day,
}

impl Brings {
    /// For a version that was saved without trying it out, such as those that come with the hub.
    pub(crate) fn guess(code: &str) -> Self {
        let has = |name| crate::defines(code, name);
        Self {
            page: !["adds", "rules", "widget"].into_iter().any(has) && !crate::elements::is_element(code)
                || has("view"),
            glance: has("glance"),
            calendar: has("calendar"),
            notices: has("notices"),
            widget: has("widget"),
            ..Self::default()
        }
    }

    /// Leaves out what this version of the hub does not know, such as a page that is gone.
    pub(crate) fn known(mut self) -> Self {
        self.adds.retain(|spot| is_spot(spot));
        if self.add_on.is_some() {
            // A page from another home stands in for nothing here, and does not see what others keep under its name.
            (self.replaces, self.everything) = (None, None);
        }
        self
    }
}
