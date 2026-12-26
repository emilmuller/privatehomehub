//! Who reads what the assistant does, see [`ModelPicker`](hub_app::ModelPicker) for which models that are.

use gpui_kit::App;
use hub_views::models;

use crate::assistant::Assistant;

/// Who gets to read `what` when the assistant does, in a sentence.
pub fn where_it_goes(what: &str, cx: &mut App) -> String {
    let assistant = Assistant::listening(cx);
    let status = assistant.read(cx).status();
    models::where_it_goes(what, status.map(|status| status.sends_to.as_slice()))
}
