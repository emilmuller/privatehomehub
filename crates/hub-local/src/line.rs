//! What goes between a computer and the hub. A computer has a connection for it, and the hub, which is a computer as well,
//! only has to say it to itself.

use std::path::Path;

use futures::{FutureExt, StreamExt, future::BoxFuture, stream::BoxStream};
use hub_client::{
    Error, Worker,
    protocol::ai::{
        computer::{ComputerNews, RunningCommand},
        computers::{ComputerCall, ComputerEvent, ComputerReady, ComputerResult, Told},
    },
};
use tokio::fs::File;
use uuid::Uuid;

type Said<'a, T = ()> = BoxFuture<'a, Result<T, Error>>;

pub trait Line: Send + Sync + 'static {
    /// What there is to do, for as long as this computer belongs to somebody.
    fn events(&self) -> BoxStream<'static, ComputerEvent>;
    /// Says that this computer can work, and returns what is waiting for it.
    fn ready<'a>(&'a self, ready: &'a ComputerReady) -> Said<'a, Vec<ComputerCall>>;
    fn result<'a>(&'a self, call: Uuid, result: &'a ComputerResult) -> Said<'a>;
    /// Answers what the person has asked for in an app on another device.
    fn tell<'a>(&'a self, ask: Uuid, told: &'a Told) -> Said<'a>;
    /// Says how a command is getting on.
    fn runs<'a>(&'a self, command: &'a RunningCommand) -> Said<'a>;
    /// Something happened here that a conversation should know.
    fn news<'a>(&'a self, conversation: Uuid, news: &'a ComputerNews) -> Said<'a>;
    /// Writes down a file that the hub has for this computer.
    fn fetch<'a>(&'a self, parcel: Uuid, into: &'a mut File) -> Said<'a>;
    /// Sends the file that the hub has asked for.
    fn send<'a>(&'a self, parcel: Uuid, file: &'a Path) -> Said<'a>;
}

impl Line for Worker {
    fn events(&self) -> BoxStream<'static, ComputerEvent> {
        self.events().boxed()
    }

    fn ready<'a>(&'a self, ready: &'a ComputerReady) -> Said<'a, Vec<ComputerCall>> {
        self.ready(ready).boxed()
    }

    fn result<'a>(&'a self, call: Uuid, result: &'a ComputerResult) -> Said<'a> {
        self.result(call, result).boxed()
    }

    fn tell<'a>(&'a self, ask: Uuid, told: &'a Told) -> Said<'a> {
        self.tell(ask, told).boxed()
    }

    fn runs<'a>(&'a self, command: &'a RunningCommand) -> Said<'a> {
        self.runs(command).boxed()
    }

    fn news<'a>(&'a self, conversation: Uuid, news: &'a ComputerNews) -> Said<'a> {
        self.news(conversation, news).boxed()
    }

    fn fetch<'a>(&'a self, parcel: Uuid, into: &'a mut File) -> Said<'a> {
        self.fetch(parcel, into).boxed()
    }

    fn send<'a>(&'a self, parcel: Uuid, file: &'a Path) -> Said<'a> {
        self.send(parcel, file).boxed()
    }
}
