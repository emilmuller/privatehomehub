//! How the app gets onto a computer and off it again. The file that people download (`hub-installer`) unpacks the app and
//! opens it with `--install`. The app puts itself in place and opens from there, without a single question. Everything
//! there is to choose comes after that, in the app.

use std::{io, path::Path, process::Command};

use hub_setup::{Answer, ask, ask_or_cancel, tell};

use crate::{NAME, drives, handing, single, welcome};

/// Says which folder the app is or was installed from.
const FROM: &str = "--from";

/// Does what somebody wants with the app as a whole, if that is what they opened it for. True if this program is done
/// then.
pub fn does(asked: &mut Vec<String>) -> bool {
    match asked.first().map(String::as_str) {
        Some("--install") => {
            install(asked.iter().skip_while(|word| *word != FROM).nth(1).map(Path::new));
        }
        Some("--uninstall") => remove(asked.iter().any(|word| word == "--quiet")),
        Some(FROM) => {
            asked.remove(0);
            if !asked.is_empty() {
                let _ = welcome::PACKAGES.set(asked.remove(0).into());
            }
            return false;
        }
        _ => return false,
    }
    true
}

/// `from` is where the file is that somebody has downloaded.
fn install(from: Option<&Path>) {
    let installed = || -> io::Result<()> {
        // Nobody wants to go back with a file that they downloaded a long time ago.
        let app = match hub_setup::newer_app() {
            Some(app) => app,
            None => {
                single::quit_other();
                hub_setup::install_app(hub_app::app_id(), &handing::all_opens())?
            }
        };
        let mut open = Command::new(app);
        // A memory stick may have the hub on it as well.
        if let Some(folder) = from.filter(|folder| hub_setup::has_packages(folder)) {
            open.arg(FROM).arg(folder);
        }
        hub_ui::let_others_come_to_front();
        open.spawn().map(drop)
    };
    if let Err(error) = installed() {
        tell(NAME, &format!("Couldn't install {NAME}.\n\n{error}"));
    }
}

fn remove(quietly: bool) {
    let sorry = |words: &str| if quietly { eprintln!("{words}") } else { tell(NAME, words) };
    // It would take away another one than people think.
    if !hub_setup::is_installed() {
        return sorry(&format!("This isn't the installed copy of {NAME}, so nothing was removed."));
    }
    let mut with_hub = false;
    if !quietly {
        let answer = if hub_setup::has_hub() {
            let question = "Uninstall the hub as well?\n\nThis computer runs your home's hub. Without it, nobody at home can \
                            connect. Your data stays on this computer and will be there if you reinstall.\n\nChoose No to \
                            uninstall only the app.";
            let answer = ask_or_cancel(NAME, question);
            with_hub = answer == Answer::Yes;
            answer
        } else {
            let question = format!("Uninstall {NAME}?\n\nYour data stays on your hub.");
            // Here, no is no.
            if ask(NAME, &question) == Answer::Yes { Answer::Yes } else { Answer::Cancel }
        };
        if answer == Answer::Cancel {
            return;
        }
    }
    single::quit_other();
    drives::remove_all();
    if let Err(error) = hub_setup::take_away(with_hub) {
        sorry(&format!("Some files couldn't be removed.\n\n{error}"));
    }
}
