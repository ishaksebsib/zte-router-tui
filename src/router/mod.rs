//! The real router, reached over HTTP. See `docs/`.

mod client;
mod crypto;
mod keychain;
mod parse;
#[cfg(test)]
mod tests;
mod ussd;
mod worker;

use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use crate::contract::Backend;

pub const DEFAULT_HOST: &str = "http://192.168.0.1";

/// Starts the backend thread. Join the handle after `Command::Quit` so it can close a USSD session.
pub fn start(host: &str) -> (Backend, JoinHandle<()>) {
    let (commands, command_queue) = mpsc::channel();
    let (event_queue, events) = mpsc::channel();
    let worker = worker::Worker::new(host, event_queue);
    let handle = thread::spawn(move || worker.run(&command_queue));
    (Backend { commands, events }, handle)
}
