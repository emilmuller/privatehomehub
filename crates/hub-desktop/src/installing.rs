//! How the app gets onto a computer and off it again. The file that people download is the app itself: opened under the
//! name of an installer, it puts itself in place and opens from there, without a single question. Everything there is to
//! choose comes after that, in the app.

use std::{io, process::Command};

use hub_setup::{Answer, ask, tell};

use crate::{NAME, drives, single, welcome};

/// Opens the installed app, and says where it was installed from.
const FROM: &str = "--from";

/// Does what somebody wants with the app as a whole, if that is what they opened it for. True if this program is done
/// then.
pub fn does(asked: &mut Vec<String>) -> bool {
    match asked.first().map(String::as_str) {
        Some("--install") => install(),
        Some("--uninstall") => remove(asked.iter().any(|word| word == "--quiet")),
        Some(FROM) => {
            asked.remove(0);
            if !asked.is_empty() {
                let _ = welcome::PACKAGES.set(asked.remove(0).into());
            }
            return false;
        }
        None if hub_setup::came_as_installer() => install(),
        _ => return false,
    }
    true
}

fn install() {
    let installed = || -> io::Result<()> {
        // Nobody wants to go back with a file that they downloaded a long time ago.
        let app = match hub_setup::newer_app() {
            Some(app) => app,
            None => {
                single::quit_other();
                hub_setup::install_app(hub_app::app_id())?
            }
        };
        let mut open = Command::new(app);
        let this = std::env::current_exe()?;
        // A memory stick may have the hub on it as well.
        if let Some(folder) = this.parent().filter(|folder| hub_setup::has_packages(folder)) {
            open.arg(FROM).arg(folder);
        }
        hub_ui::let_others_come_to_front();
        open.spawn().map(drop)
    };
    if let Err(error) = installed() {
        tell(NAME, &format!("{NAME} could not be installed.\n\n{error}"));
    }
}

fn remove(quietly: bool) {
    let sorry = |words: &str| if quietly { eprintln!("{words}") } else { tell(NAME, words) };
    // It would take away another one than people think.
    if !hub_setup::is_installed() {
        return sorry(&format!("This is not the {NAME} that is installed on this computer, so nothing was removed."));
    }
    let has_hub = hub_setup::has_hub();
    let question = if has_hub {
        format!(
            "Remove {NAME} from this computer?\n\nThe hub of your home runs here too, and stops for everybody. \
             Everything in it stays on this computer, and is there again when you install it once more."
        )
    } else {
        format!("Remove {NAME} from this computer?\n\nEverything of your home stays on your hub.")
    };
    if !quietly && ask(NAME, &question) == Answer::No {
        return;
    }
    single::quit_other();
    drives::remove_all();
    if let Err(error) = hub_setup::take_away() {
        sorry(&format!("Not everything could be removed.\n\n{error}"));
    }
}
