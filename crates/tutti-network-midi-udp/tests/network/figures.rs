//! The figures the tests and the bench run their links with: forward error correction,
//! retransmission and Retransmit Requests on, which a `Builder` leaves off, and a 10 ms idle
//! interval so the idle declarations of a short test are seen.

use std::num::{NonZeroU8, NonZeroUsize};
use std::time::Duration;
use tutti_network_midi::authentication::Admission;
use tutti_network_midi::config::{RepeatDelay, RetransmitRequestDelay};
use tutti_network_midi::ump_data::{Fec, IdleInterval, RetransmitBuffer, RetransmitRequestLimit};
use tutti_network_midi_udp::Builder;

/// The recovery figures of a link: two forward error correction repeats (M2-124 7.2.2's
/// recommendation), 256 commands kept for Retransmit Requests, up to five requests for a gap, a
/// first Zero Length UMP Data Command after 10 ms, a 10 ms Retransmit Request delay (7.2.3) and
/// a 500 ms repeat interval (6.2 recommends 300 ms to 2 s).
///
/// # Panics
///
/// Never: every figure is within its type's range.
#[must_use]
pub(crate) fn builder() -> Builder {
    Builder::new()
        .admission(Admission::Open)
        .fec(Some(Fec::new(NonZeroU8::new(2).unwrap())))
        .retransmit_buffer(Some(RetransmitBuffer::new(NonZeroUsize::new(256).unwrap())))
        .retransmit_request_limit(Some(RetransmitRequestLimit::new(
            NonZeroU8::new(5).unwrap(),
        )))
        .idle_interval(
            IdleInterval::new(Duration::from_millis(10)).expect("10 ms is within 1 ms to 300 ms"),
        )
        .retransmit_request_delay(
            RetransmitRequestDelay::new(Duration::from_millis(10)).expect("within 1 ms to 1 h"),
        )
        .repeat_delay(RepeatDelay::new(Duration::from_millis(500)).expect("within 1 ms to 1 h"))
}
