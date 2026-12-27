//! Runs the programs of the AI on this device and shows them between everything else: games, simulations, 3D and whatever
//! else a web page can be.
//!
//! Such a program has a page that reaches nothing, see `hub-sealed`. A web engine runs it where nobody sees it, and this
//! crate draws what it films and passes on what somebody does with the pointer and the keyboard. So a program scrolls with
//! a chat, has round corners, and menus open in front of it, as with everything else in the app.
//!
//! - [`Runner`] is one program and its view.
//! - `engine` starts the web engine. It ends when no program needs it.
//! - `running` keeps few programs going at the same time, however many a chat has.
//! - `still` gets a picture of a program from the hub where none can run.
//! - `large` shows a program in a window of its own.

#[cfg_attr(target_family = "wasm", path = "engine_in_browser.rs")]
mod engine;
mod large;
mod pointer;
mod runner;
mod running;
mod still;

pub use runner::{Event, Runner};
