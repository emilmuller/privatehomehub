//! Videos don't play in a browser yet, see `hub_player`.

use gpui_kit::App;
use hub_client::protocol::File;
use hub_player::Player;

pub fn player(_: &File, _: u32, _: &App) -> Player {
    Player::refusing()
}
