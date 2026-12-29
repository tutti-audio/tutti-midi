//! The macOS backend: Core MIDI, through `tutti-core-midi`, as an implementation of
//! [`ClientInterface`](crate::custom::ClientInterface) and its handles.
//!
//! # One client per process
//!
//! A process has one Core MIDI client, made once and never disposed (Apple's `MIDIClientDispose`
//! documentation: do not dispose a client; disposing the last one may make the MIDI server exit).
//! So at most one [`Client`](crate::Client) of this crate is open in a process: a second `open`
//! while one is open is [`Error::ResourceBusy`](crate::Error::ResourceBusy), and so is an `open` in
//! a process where another user of `tutti-core-midi` made the client. A `Client` that is closed or
//! dropped leaves the process's Core MIDI client in place, and the next `open` uses it.
//!
//! The process's client is named by the first `open` that makes it
//! ([`Builder::name`](crate::Builder::name)); a later `Client` with another name uses that one. A
//! `Client` keeps the claim on the process's client until it is closed or dropped: after a start
//! that failed or timed out a second `open` is `ResourceBusy` until then, and a `close` whose join
//! timed out keeps it until the drop.
//!
//! # Threads
//!
//! Core MIDI delivers the notifications of the process's client to the run loop that was current
//! when the client was first made, and only while a thread runs that loop; Apple says not to
//! dispose the client. So the process has one thread named `tutti-midi-os` that makes the client
//! and then runs its loop for the rest of the process. The first `open` starts it, it sits idle
//! while no [`Client`](crate::Client) is open, and it is never joined: it is the lifecycle of the
//! OS's client, not of a `Client`. A notification that changes the ports reaches the open `Client`.
//!
//! Each `Client` has a thread of its own as well, named the same, which asks the process thread for
//! the client, waits for it for at most
//! [`Settings::start_timeout`](crate::custom::Settings::start_timeout), and then lists the ports
//! each time a notification says they changed. It is joined by
//! [`Client::close`](crate::Client::close) within
//! [`Settings::close_timeout`](crate::custom::Settings::close_timeout). Because the process thread
//! outlives every `Client`, a `Client` opened after another closed lists what appeared in between.
//!
//! `open` returns at once. The first listing, and so [`Event::Ready`](crate::Event::Ready), follows
//! the client's start, and a start that fails ends the client with the error
//! ([`Client::error`](crate::Client::error) and the hook).
//!
//! The making of the client is not repeated. Core MIDI's server exits a few seconds after its last
//! client, and a process whose first call meets it as it exits gets status -304 from that call and
//! from every later one, while other processes get a new server (macOS 26.6; tried for 90 seconds,
//! with the main run loop run, from another thread and after other calls). That start fails at once
//! with [`Unavailable::ServiceExited`](crate::Unavailable::ServiceExited). A later `open` asks Core
//! MIDI again.
//!
//! # Ports
//!
//! The sources are the input ports and the destinations the output ports, each under its
//! `MIDIUniqueID` ([`PortId`](crate::PortId), and
//! [`OsPortIdentity::CoreMidi`](crate::OsPortIdentity)). `Port::protocol` is the endpoint's
//! `kMIDIPropertyProtocolID`, and `Port::protocols` and `Port::endpoint` come from the UMP Endpoint
//! Core MIDI reports for it; a field the system does not report is `None`.
//!
//! # UMP discovery
//!
//! The system does the discovery of UMP Endpoints itself: it sends Endpoint
//! Discovery and Function Block Discovery (M2-104 sections 7.1.1 and 7.1.8), runs MIDI-CI
//! Discovery (`MIDICIDeviceManager`) and keeps the answers in a cache that the backend reads
//! (`MIDIUMPEndpointManager`). The backend never sends UMP Stream discovery of its own on this
//! system.
//! The cache's four notifications (an Endpoint added, removed or updated, and a Function Block
//! updated) are reported as the port changes they are: the list is read again, which reads each
//! Endpoint's report again, and a port whose Endpoint changed is reported as
//! [`Event::Present`](crate::Event::Present) again. The list is read again only for a source, a
//! destination or a UMP Endpoint that was added, removed or changed, as the notification's payload
//! says; a device's or an entity's own change does not. The notifications arrive on the thread that
//! runs the client's loop (macOS 26.6; Apple names none), with the client's own notifications
//! for the same change.
//!
//! # Time
//!
//! An output that closes with packets still scheduled unschedules them with `MIDIFlushOutput`,
//! which takes a destination and no narrower scope: it cancels everything scheduled to that
//! destination, other clients' events included (Apple's header: all pending MIDI events scheduled
//! to be sent to the destination are unscheduled).
//!
//! A packet is stamped in host time (`mach_absolute_time` ticks), which the input pairs with the
//! client's clock once per delivered list, and `send_at` converts the same way.
//!
//! # Virtual endpoints
//!
//! `publish` makes a `MIDIUMPMutableEndpoint` through the binding's `VirtualEndpoint`. It runs on
//! the main thread, as Apple documents the class, and blocks there. It first waits until the
//! process's client is made, for at most the same time as for a step. Core MIDI refuses a step with
//! `kMIDINotPermitted` (-10844) for a few milliseconds while other processes create endpoints, so
//! each step is repeated for at most
//! [`Settings::publish_timeout`](crate::custom::Settings::publish_timeout) and then fails with
//! [`Error::TimedOut`](crate::Error::TimedOut). The [`VirtualEndpoint`](crate::VirtualEndpoint)
//! stays on the main thread; its [`Sender`](crate::virtual_endpoint::Sender) sends through the
//! binding's `UmpSender`, and what other applications write reaches its
//! [`Receiver`](crate::virtual_endpoint::Receiver) from Core MIDI's thread. The endpoint's own
//! source and destination are never in the list of ports. What is lost of what is written to it is
//! counted as it arrives.

mod callback;
#[cfg(target_os = "macos")]
mod client;
#[cfg(target_os = "macos")]
mod event_list;
#[cfg(target_os = "macos")]
mod input;
#[cfg(target_os = "macos")]
mod listing;
#[cfg(target_os = "macos")]
mod output;
#[cfg(target_os = "macos")]
mod process;
#[cfg(target_os = "macos")]
mod thread;
#[cfg(target_os = "macos")]
mod virtual_endpoint;

#[cfg(target_os = "macos")]
pub(crate) use client::open;
