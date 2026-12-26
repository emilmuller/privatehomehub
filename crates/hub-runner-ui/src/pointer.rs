//! What the pointer looks like, and who gets the wheel.

use gpui_kit::CursorStyle;
use hub_sealed::Under;

/// From what CSS calls it.
pub(crate) fn cursor(name: &str) -> CursorStyle {
    // It can be a list with pictures, and what comes last is for whoever doesn't know those.
    match name.rsplit(',').next().unwrap_or_default().trim() {
        "pointer" => CursorStyle::PointingHand,
        "text" => CursorStyle::IBeam,
        "vertical-text" => CursorStyle::IBeamCursorForVerticalLayout,
        "crosshair" | "cell" => CursorStyle::Crosshair,
        "grab" | "move" | "all-scroll" => CursorStyle::OpenHand,
        "grabbing" => CursorStyle::ClosedHand,
        "not-allowed" | "no-drop" => CursorStyle::OperationNotAllowed,
        "ew-resize" | "e-resize" | "w-resize" => CursorStyle::ResizeLeftRight,
        "ns-resize" | "n-resize" | "s-resize" => CursorStyle::ResizeUpDown,
        "nwse-resize" | "nw-resize" | "se-resize" => CursorStyle::ResizeUpLeftDownRight,
        "nesw-resize" | "ne-resize" | "sw-resize" => CursorStyle::ResizeUpRightDownLeft,
        "col-resize" => CursorStyle::ResizeColumn,
        "row-resize" => CursorStyle::ResizeRow,
        _ => CursorStyle::Arrow,
    }
}

/// Whether the program gets the wheel, or what is around it. A program that zooms would stop everybody who scrolls past
/// it, so it only gets the wheel once somebody has pressed something in it.
pub(crate) fn takes_wheel(under: &Under, up: f32, is_used: bool) -> bool {
    under.turns && is_used || up > 0. && under.up || up < 0. && under.down
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_gets_stuck_while_scrolling_past() {
        let scene = Under { turns: true, ..Under::default() };
        assert!(!takes_wheel(&scene, -3., false) && takes_wheel(&scene, -3., true));
        let at_its_end = Under { up: true, ..Under::default() };
        assert!(takes_wheel(&at_its_end, 3., false) && !takes_wheel(&at_its_end, -3., false));
    }

    #[test]
    fn the_last_cursor_is_the_one_that_everybody_knows() {
        assert_eq!(cursor("url(data:image/png;base64,AAAA) 4 4, grab"), CursorStyle::OpenHand);
        assert_eq!(cursor("auto"), CursorStyle::Arrow);
    }
}
