//! One device in a call, as the hub in the middle sees it: an app of the hub, or the browser of a guest.

use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

use crate::{
    Result,
    browser::Browser,
    line::{Lane, Line, Step},
    pieces::Missing,
};

pub(crate) enum End {
    App(Box<Line>),
    Browser(Box<Browser>),
}

impl End {
    pub fn open(&mut self, lane: Lane) {
        match self {
            Self::App(line) => line.open(lane),
            Self::Browser(browser) => browser.open(lane),
        }
    }

    /// Somebody else is gone.
    pub fn close(&mut self, whose: u16) {
        if let Self::Browser(browser) = self {
            browser.close(whose);
        }
    }

    pub fn is_near(&self) -> bool {
        matches!(self, Self::App(line) if line.is_near())
    }

    pub fn is_for(&self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> bool {
        match self {
            Self::App(line) => line.is_for(now, from, to, data),
            Self::Browser(browser) => browser.is_for(now, from, to, data),
        }
    }

    pub fn arrived(&mut self, now: Instant, from: SocketAddr, to: SocketAddr, data: &[u8]) -> Result<()> {
        match self {
            Self::App(line) => line.arrived(now, from, to, data),
            Self::Browser(browser) => browser.arrived(now, from, to, data),
        }
    }

    pub fn tick(&mut self, now: Instant) -> Result<()> {
        match self {
            Self::App(line) => line.tick(now),
            Self::Browser(browser) => browser.tick(now),
        }
    }

    pub fn step(&mut self) -> Result<Step> {
        match self {
            Self::App(line) => line.step(),
            Self::Browser(browser) => browser.step(),
        }
    }

    pub fn send(&mut self, now: Instant, lane: Lane, time: u32, last: bool, data: Vec<u8>) {
        match self {
            Self::App(line) => line.send(now, lane, time, last, data),
            Self::Browser(browser) => browser.send(now, lane, time, &data),
        }
    }

    pub fn ask_for(&mut self, lane: Lane, missing: &[Missing]) {
        match self {
            Self::App(line) => line.ask_for(lane, missing),
            Self::Browser(browser) => browser.ask_for(lane),
        }
    }

    pub fn ask_for_whole(&mut self, lane: Lane) {
        match self {
            Self::App(line) => line.ask_for_whole(lane),
            Self::Browser(browser) => browser.ask_for_whole(lane),
        }
    }

    /// Pieces of pictures that it missed, and when each picture was recorded.
    pub fn send_again(&mut self, now: Instant, lane: Lane, pieces: Vec<(u32, Vec<u8>)>) {
        match self {
            Self::App(line) => line.send_again(now, lane, pieces),
            Self::Browser(browser) => {
                pieces.into_iter().for_each(|(time, piece)| browser.send(now, lane, time, &piece));
            }
        }
    }

    pub fn waits(&mut self, now: Instant, lane: Lane) -> Duration {
        match self {
            Self::App(line) => line.waits(now, lane),
            Self::Browser(browser) => browser.waits(now, lane),
        }
    }

    pub fn want(&mut self, bits: u32) {
        match self {
            Self::App(line) => line.want(bits),
            Self::Browser(browser) => browser.want(bits),
        }
    }
}
