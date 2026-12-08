//! A client for the messages API of Graywolf APRS (<https://github.com/chrissnell/graywolf>).
//!
//! Graywolf does the APRS work: it decides which messages are for the station or one of its
//! group labels, acknowledges them, drops repeats, retries what it sends, and chooses RF or
//! APRS-IS. This crate only listens to its announcements and hands it replies, so a program built
//! on it never keys the radio and never acknowledges a message a second time.
//!
//! Written against Graywolf 0.14.14 (commit `bde16a1`). `docs/graywolf-api.md` in this
//! repository lists every endpoint used and what Graywolf does behind it.

pub mod client;
pub mod sse;
pub mod types;
pub mod watch;

pub use client::{Client, Error, EventStream, StreamItem};
pub use types::*;
pub use watch::{Seen, WatchRules, addressee, station};

/// APRS's limit on message text (APRS 1.01, chapter 14), which Graywolf enforces unless its
/// operator raised it.
pub const MAX_MESSAGE_TEXT: u32 = 67;
