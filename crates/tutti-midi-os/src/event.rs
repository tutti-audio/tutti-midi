//! What the client and its inputs deliver: [`Event`] and [`Arrival`].

use tutti_ump::{Instant, Ump};

use crate::{Port, PortId};

/// News about the list of ports: a device appeared or disappeared.
///
/// Read them with [`Client::next_event`](crate::Client::next_event). The list in
/// [`Client::ports`](crate::Client::ports) is updated before the event is queued, so a port
/// reported as present is already there.
///
/// A failure of the whole client is not an event. It is [`Client::error`](crate::Client::error),
/// and the [`Builder::notify`](crate::Builder::notify) function is called.
///
/// # Examples
///
/// ```no_run
/// use tutti_midi_os::{Client, Event};
///
/// # fn demo(client: &Client) {
/// while let Some(event) = client.next_event() {
///     match event {
///         Event::Ready => println!("every port has been listed"),
///         Event::Present(port) => println!("present: {}", port.name),
///         Event::Gone(id) => println!("gone: port {id}"),
///         _ => {}
///     }
/// }
/// # }
/// ```
///
/// `Event` is `Send` and `Sync`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[allow(
    clippy::large_enum_variant,
    reason = "a Port is the list changing, which is rare; a box would put an allocation on the thread's path and the API would name it"
)]
pub enum Event {
    /// The first list is complete: every port present now came as a
    /// [`Present`](Self::Present) before this.
    Ready,
    /// A port appeared, or a listed one changed its name, direction, protocol or endpoint.
    ///
    /// The same port may be reported again unchanged, which is harmless.
    Present(Port),
    /// The port with this id disappeared.
    Gone(PortId),
}

/// A MIDI packet received from a port, and when it arrived.
///
/// The time is one of the client's clock ([`Client::now`](crate::Client::now)). It is never later
/// than the moment you read the packet, and never earlier than that of the packet before it on the
/// same input. Times of two clients, or of a client and a network link, cannot be compared.
///
/// # Examples
///
/// ```no_run
/// # fn demo(input: &tutti_midi_os::Input) {
/// while let Some(arrival) = input.next_event() {
///     let micros = arrival.arrived_at.as_micros();
///     println!("{:08x?} at {micros} us", arrival.ump.words());
/// }
/// # }
/// ```
///
/// `Arrival` is `Send` and `Sync`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Arrival {
    /// The packet, in the protocol the input was opened in.
    pub ump: Ump,
    /// When it arrived, by the client's clock.
    ///
    /// # Platform-specific behavior
    ///
    /// The time comes from the system's stamp: the kernel's on Linux, the host clock on macOS, the
    /// driver's on WinMM, the service's on Windows MIDI Services and the event's `timeStamp` in a
    /// browser. Where a stamp is missing or unusable, it is the time the crate read the data.
    pub arrived_at: Instant,
}

impl Arrival {
    /// Creates the arrival of `ump` at `arrived_at`.
    ///
    /// Only a [`custom`](crate::custom) backend needs this.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::Arrival;
    /// use tutti_midi_os::tutti_ump::{Instant, Ump};
    ///
    /// // A Note On for middle C, 1.5 milliseconds after the client opened.
    /// let note_on = Ump::masked([0x2090_3C64, 0, 0, 0]);
    /// let arrival = Arrival::new(note_on, Instant::from_micros(1500));
    /// assert_eq!(arrival.arrived_at.as_micros(), 1500);
    /// ```
    #[must_use]
    pub const fn new(ump: Ump, arrived_at: Instant) -> Self {
        Self { ump, arrived_at }
    }
}
