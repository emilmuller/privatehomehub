//! What a page shows, worked out without drawing it, so that every app shows the same.
//!
//! Everything here is a function of what the hub says. No I/O, no clock of its own, no colors and no fonts: an app asks
//! where things go and draws them in its own way. A browser runs this too, so there is no `Instant` of `std`, no thread, no
//! file and no tokio in it.
//!
//! - [`pages`] lists everything there is to open, and [`home`] what stands on Home. [`screens`] knows where people find
//!   what programs do.
//! - [`chat`] turns a chat into lines, says who reads along and who can't be reached, and what can be done with it.
//! - [`conversations`] knows which chats with the assistant there are and what is new in them.
//! - [`conversation`] is one with the assistant, with what it did for each answer. [`tasks`] says when it works by itself,
//!   [`autonomy`] how much it does without being asked, and [`models`] which models are worth choosing and what they cost.
//! - [`team`] puts the assistant and its helpers side by side on one line of time, with what they said to each other.
//! - [`calendar`] puts events into the days of a week or a month, and [`hours`] into one line for a day.
//! - [`calls`] says whom a call is with, and who wants to come in.
//! - [`photos`] says what a list of photos is called and which come back on this day, and it crops one. [`wall`] says
//!   where every photo goes, and [`collage`] fills a frame with a few of them.
//! - [`files`] knows what kind of thing a file is, sorts files, finds the way to a folder and says what can be done with
//!   some of them. It also brings together what several people did to one text. [`backups`] says whether everything is safe, and what a place for copies costs.
//! - [`wiki`] makes paragraphs, tables and lists of the lines of a page, and [`wiki_sources`] says where they come from.
//! - [`mail`] says who wrote what, and what becomes of it. [`moments`] offers when it comes back or goes out.
//! - [`map`] says what is written on a map, where it is written, and which programs know the way. [`locations`] says who
//!   shares where they are, and for how much longer.
//! - [`audience`] says who may see something, [`choosing`] what comes of selecting several groups and people for it, and
//!   [`access`] everything else about who gets at it and where it is kept.
//! - [`homes`] says how other homes are and what they can do with this one, and [`sharing`] what people should know before
//!   they share something. [`ai_sees`] says what the AI may look at by itself, who gets it and what it costs.
//! - [`sources`] says how it goes with other systems that the hub imports from.
//! - [`house`] says how devices are, which rooms they are in and what is worth knowing about them.
//! - [`weather`] says what comes in the next hours, and what is known about a moment.
//! - [`notes`] says when a note goes and where it hangs, and [`who`] who sees a post and who likes it.
//! - [`today`] is what is the matter today, without what somebody has just settled.
//! - [`notices`] says what is worth a sound, and [`emoji`] which words are shown large.
//! - [`activity`] says what people and the hub did. [`search`] makes lines of what the hub has found.
//! - [`to_add`] says what a sentence is as a task, and on which list it goes.
//! - [`people`] finds somebody by name or email address.
//! - [`children`] says what a child has asked for, and what whoever manages it has said.
//! - [`updates`] says how it stands with new versions of the hub.
//! - [`kinds`] calls the kind of a thing by its name.
//! - [`pending`] holds what somebody did until the hub says it too, so that nothing flickers.

pub mod access;
pub mod activity;
pub mod ai_sees;
pub mod audience;
pub mod autonomy;
pub mod backups;
pub mod calendar;
pub mod called;
pub mod calls;
pub mod chat;
pub mod children;
pub mod choosing;
pub mod collage;
pub mod conversation;
pub mod conversations;
pub mod emoji;
pub mod files;
pub mod home;
pub mod homes;
pub mod hours;
pub mod house;
pub mod kinds;
pub mod locations;
pub mod machine;
pub mod mail;
pub mod map;
pub mod models;
pub mod moments;
pub mod notes;
pub mod notices;
pub mod pages;
pub mod paper;
pub mod pending;
pub mod people;
pub mod photos;
pub mod screens;
pub mod search;
pub mod sharing;
pub mod sources;
pub mod tasks;
pub mod team;
pub mod to_add;
pub mod today;
pub mod updates;
pub mod wall;
pub mod weather;
pub mod who;
pub mod wiki;
pub mod wiki_sources;
