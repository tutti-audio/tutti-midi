//! [`Settings`]: what [`Builder`](crate::Builder) was given, checked.

use std::time::Duration;

/// The settings of a client, as [`Builder::open`](crate::Builder::open) checked them: every one is
/// within the range its [`Builder`](crate::Builder) method documents, and `name` is a valid client
/// name where the system limits it. A backend reads them with
/// [`Context::settings`](crate::custom::Context::settings).
///
/// `Settings` is `Send` and `Sync`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Settings {
    /// The client's name, shown to other applications ([`Builder::name`](crate::Builder::name)).
    pub name: String,
    /// The most items each queue holds ([`Builder::event_capacity`](crate::Builder::event_capacity)).
    /// The queues of the client's events and of every input are made by this crate with it.
    pub event_capacity: usize,
    /// The most packets one output holds for `send_at`
    /// ([`Builder::scheduled_capacity`](crate::Builder::scheduled_capacity)).
    pub scheduled_capacity: usize,
    /// The most bytes of one System Exclusive message a backend of MIDI 1.0 bytes assembles
    /// ([`Builder::sysex_capacity`](crate::Builder::sysex_capacity)).
    pub sysex_capacity: usize,
    /// How often a backend whose system gives no notice of a change lists again
    /// ([`Builder::list_interval`](crate::Builder::list_interval)).
    pub list_interval: Duration,
    /// How long the start of the system's service may take
    /// ([`Builder::start_timeout`](crate::Builder::start_timeout)).
    pub start_timeout: Duration,
    /// How long each step of a publish is retried
    /// ([`Builder::publish_timeout`](crate::Builder::publish_timeout)).
    pub publish_timeout: Duration,
    /// How long a close waits ([`Builder::close_timeout`](crate::Builder::close_timeout)).
    pub close_timeout: Duration,
    /// Whether System Exclusive messages are allowed ([`Builder::sysex`](crate::Builder::sysex)).
    pub sysex: bool,
}
