//! What the client and its inputs deliver: [`Event`] and [`Arrival`].

use tutti_ump::{Instant, Ump};

use crate::{Port, PortHandle};

/// A change of the list of ports, read with [`Client::next_event`](crate::Client::next_event).
///
/// The list [`Client::ports`](crate::Client::ports) returns is updated before an event is
/// queued, so the list and the events are one reading. The failure of the whole client is not an
/// event: it is [`Client::error`](crate::Client::error), [`Client::is_closed`](crate::Client::is_closed)
/// and a call of the [`Builder::notify`](crate::Builder::notify) hook.
///
/// `Event` is `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// use tutti_midi_os::{Client, Event};
///
/// # fn main() -> Result<(), tutti_midi_os::Error> {
/// let client = Client::open()?;
/// while let Some(event) = client.next_event() {
///     match event {
///         Event::Ready => println!("listed"),
///         Event::Present(port) => println!("present: {}", port.name),
///         Event::Gone(handle) => println!("gone: {}", u64::from(handle)),
///         _ => {}
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "a Port is the list changing, which is rare; a box would put an allocation on the thread's path and the API would name it"
)]
pub enum Event {
    /// The first listing is complete: every port present now was reported by a
    /// [`Present`](Self::Present) before this.
    Ready,
    /// A port connected, or its name, direction, protocol or endpoint changed. Repeating an
    /// unchanged one is harmless.
    Present(Port),
    /// The port was disconnected.
    Gone(PortHandle),
}

/// A UMP packet that arrived on an [`Input`](crate::Input) and the time it arrived.
///
/// `at` is an instant of the client's clock ([`Client::now`](crate::Client::now)): never after the
/// time the packet was read, and never before the one ahead of it on the same input. Instants of
/// two clients, or of a client and a network link, do not compare (see the crate's "Time"
/// section).
///
/// `Arrival` is `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// # use tutti_midi_os::Input;
/// # fn demo(input: &Input) {
/// while let Some(arrival) = input.next_event() {
///     println!("{:08x?} at {} us", arrival.ump.words(), arrival.at.as_micros());
/// }
/// # }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrival {
    /// The packet, in the protocol the input was opened in.
    pub ump: Ump,
    /// When it arrived.
    pub at: Instant,
}
