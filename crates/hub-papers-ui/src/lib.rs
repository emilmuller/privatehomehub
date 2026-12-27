//! Letters, invoices and invitations in the app.
//!
//! There is no page for them: somebody gives a letter to the assistant or opens a mail, and [`Suggestions`] shows right
//! there what the hub would add because of it, with a [`proposal`] for each thing to add, change or dismiss.

mod edit;
mod proposal;
mod suggestions;

pub use suggestions::{Resizes, Suggestions};

use hub_ui::Icon;

/// The tables on the hub that say what there is to see here.
const TOPICS: &[&str] = &["papers", "paper_proposals", "to_dos", "to_do_lists"];
const LETTER: Icon = Icon::Named("mail-open");
