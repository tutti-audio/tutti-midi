//! [`Settings`]: what [`Builder`](crate::Builder) was given, checked.

use std::time::Duration;

/// The settings a client was opened with, already checked.
///
/// Every value is in the range its [`Builder`](crate::Builder) method gives. A backend reads them
/// with [`Context::settings`](crate::custom::Context::settings).
///
/// `Settings` is `Send` and `Sync`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Settings {
    /// The client's name, shown to other applications ([`Builder::name`](crate::Builder::name)).
    pub name: String,
    /// The most items each queue keeps
    /// ([`Builder::event_capacity`](crate::Builder::event_capacity)).
    ///
    /// The crate makes the queues with it.
    pub event_capacity: usize,
    /// The most packets one output keeps for `send_at`
    /// ([`Builder::scheduled_capacity`](crate::Builder::scheduled_capacity)).
    pub scheduled_capacity: usize,
    /// The longest System Exclusive message to put together from MIDI 1.0 bytes
    /// ([`Builder::sysex_capacity`](crate::Builder::sysex_capacity)).
    pub sysex_capacity: usize,
    /// How often to list again, if the system gives no notice of a change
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
