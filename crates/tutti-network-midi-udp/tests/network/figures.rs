//! The figures the tests and the bench run their links with: forward error correction,
//! retransmission and Retransmit Requests on, which a `Builder` leaves off, and a 10 ms idle
//! interval so the idle declarations of a short test are seen.

use std::time::Duration;
use tutti_network_midi::authentication::Admission;
use tutti_network_midi_udp::Builder;

/// The recovery figures of a link: two forward error correction repeats (M2-124 7.2.2's
/// recommendation), 256 commands kept for Retransmit Requests, up to five requests for a gap, a
/// first Zero Length UMP Data Command after 10 ms, a 10 ms Retransmit Request delay (7.2.3) and
/// a 500 ms repeat interval (6.2 recommends 300 ms to 2 s).
#[must_use]
pub(crate) fn builder() -> Builder {
    Builder::new()
        .admission(Admission::Open)
        .fec(Some(2))
        .retransmit_buffer(Some(256))
        .retransmit_request_limit(Some(5))
        .idle_interval(Duration::from_millis(10))
        .retransmit_request_delay(Duration::from_millis(10))
        .repeat_delay(Duration::from_millis(500))
}
