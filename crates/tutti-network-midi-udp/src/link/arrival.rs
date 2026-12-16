//! [`Arrival`]: an event of the link with the time it arrived, and the order a full queue keeps
//! events in.

use tutti_network_midi::Event;
use tutti_ump::Instant;

/// An event reported by a [`NetworkLink`](crate::NetworkLink), with the time it was received:
/// what [`next_event`](crate::NetworkLink::next_event) returns.
///
/// `at` is a reading of [`NetworkLink::now`](crate::NetworkLink::now). Instants of two links do not
/// compare (see the crate's "Time" section).
///
/// # Examples
///
/// ```no_run
/// # use tutti_network_midi_udp::{NetworkLink, Arrival};
/// # fn demo(link: NetworkLink<tutti_network_midi::Client>) {
/// while let Some(Arrival { event, at }) = link.next_event() {
///     println!("{event:?} at {} us", at.as_micros());
/// }
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrival {
    /// What happened: a Session changed, or MIDI arrived.
    pub event: Event,
    /// When the link received the event, as a reading of [`NetworkLink::now`](crate::NetworkLink::now).
    pub at: Instant,
}

/// The place of an event in the overflow rule of the link's queue ([`Queue`](crate::queue::Queue)): higher is kept
/// longer. This is the rule of the endpoint's own queue and, like it, this crate's choice, not
/// M2-124's. An `Ump` or a `Nak` ranks lowest. Next rank the events of a Session
/// (`Established`, `Invitation`, `Closed`, `AuthenticationFailed`, `CryptoNonceError`). Highest
/// rank the events for which [`Event::may_leave_hanging_notes`] is `true`, which M2-124 sections
/// 6.11 and 7.2.4 say the application may need to hear of to stop hanging notes.
pub(super) fn rank(event: &Event) -> u8 {
    // No wildcard: a variant the specification crate adds fails to compile here until it is ranked.
    match event {
        Event::Ump { .. } | Event::Nak { .. } => 0,
        Event::Established { .. }
        | Event::Invitation { .. }
        | Event::Closed { .. }
        | Event::AuthenticationFailed { .. }
        | Event::CryptoNonceError { .. } => 1,
        Event::SessionReset { .. } | Event::UmpDataLost { .. } => 2,
    }
}
