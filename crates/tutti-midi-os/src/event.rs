//! What the client and its inputs deliver: [`Event`] and [`Arrival`].

use tutti_ump::{Instant, Ump};

use crate::{Port, PortId};

/// A report about the list of ports, read with [`Client::next_event`](crate::Client::next_event).
///
/// [`Client::ports`](crate::Client::ports) is updated before the event is queued, so a port
/// reported by [`Event::Present`] is already in the list. The failure of the whole client is not an
/// event: it is [`Client::error`](crate::Client::error),
/// [`Client::is_closed`](crate::Client::is_closed) and a call of the
/// [`Builder::notify`](crate::Builder::notify) function.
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
///         Event::Gone(id) => println!("gone: {}", u64::from(id)),
///         _ => {}
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "a Port is the list changing, which is rare; a box would put an allocation on the thread's path and the API would name it"
)]
pub enum Event {
    /// The first listing is complete: every port present now was reported by a
    /// [`Present`](Self::Present) before this.
    Ready,
    /// A port appeared, or a port already listed changed its name, direction, protocol or
    /// endpoint. Reading the same port again unchanged is harmless.
    Present(Port),
    /// The port with this id disappeared.
    Gone(PortId),
}

/// A UMP packet that arrived on an [`Input`](crate::Input) and the time it arrived.
///
/// `arrived_at` is an instant of the client's clock ([`Client::now`](crate::Client::now)): never after the
/// time the packet was read, and never before the one ahead of it on the same input. Instants of
/// two clients, or of a client and a network link, cannot be compared (see the crate's "Time"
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
///     println!("{:08x?} at {} us", arrival.ump.words(), arrival.arrived_at.as_micros());
/// }
/// # }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Arrival {
    /// The packet, in the protocol the input was opened in.
    pub ump: Ump,
    /// When it arrived.
    pub arrived_at: Instant,
}

impl Arrival {
    /// The arrival of `ump` at `arrived_at`, an instant of the client's clock.
    ///
    /// Only a backend makes an `Arrival`.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::Arrival;
    /// use tutti_midi_os::tutti_ump::{Instant, Ump};
    ///
    /// let note_on = Ump::masked([0x2090_3C64, 0, 0, 0]);
    /// let arrival = Arrival::new(note_on, Instant::from_micros(1500));
    /// assert_eq!(arrival.arrived_at.as_micros(), 1500);
    /// ```
    #[must_use]
    pub const fn new(ump: Ump, arrived_at: Instant) -> Self {
        Self { ump, arrived_at }
    }
}
