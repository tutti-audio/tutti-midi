//! [`NoteEndRetry`]: when to offer a port the ends of notes again.

use std::time::Duration;

use web_time::Instant;

/// The wait before the ends that a port refused are offered again. No system says when it has room.
const NOTE_END_RETRY_INTERVAL: Duration = Duration::from_millis(10);

/// How long after its drop a connection goes on offering them.
pub(super) const GIVE_UP_NOTE_ENDS_AFTER: Duration = Duration::from_secs(1);

/// When to offer a port again the ends of notes that it refused, and when a dropped connection
/// stops.
#[derive(Debug, Default)]
pub(super) struct NoteEndRetry {
    /// `None` while nothing is to be offered again.
    next_offer_at: Option<Instant>,
    /// Set once the connection is dropped.
    give_up_at: Option<Instant>,
}

impl NoteEndRetry {
    /// Takes that the ends were offered at `now`, and whether some of them still wait.
    pub(super) fn record_offer(&mut self, now: Instant, are_waiting: bool) {
        self.next_offer_at = are_waiting.then(|| now + NOTE_END_RETRY_INTERVAL);
    }

    /// Stops offering, because the port is gone. A port that is opened is offered them at once.
    pub(super) fn pause_offers(&mut self) {
        self.next_offer_at = None;
    }

    pub(super) fn start_give_up_timer(&mut self, now: Instant) {
        self.give_up_at.get_or_insert(now + GIVE_UP_NOTE_ENDS_AFTER);
    }

    pub(super) fn is_offer_due(&self, now: Instant) -> bool {
        self.next_offer_at
            .is_some_and(|next_offer_at| now >= next_offer_at)
    }

    /// Whether a dropped connection has nothing left to do.
    pub(super) fn is_finished(&self, now: Instant, are_waiting: bool) -> bool {
        self.give_up_at
            .is_some_and(|give_up_at| !are_waiting || now >= give_up_at)
    }

    /// Returns when something is due next, or `None` if nothing is.
    pub(super) fn next_due_at(&self) -> Option<Instant> {
        self.next_offer_at.into_iter().chain(self.give_up_at).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_that_wait_are_offered_again_after_the_interval() {
        let start = Instant::now();
        let mut retry = NoteEndRetry::default();
        assert!(!retry.is_offer_due(start + GIVE_UP_NOTE_ENDS_AFTER));
        assert_eq!(retry.next_due_at(), None);

        retry.record_offer(start, true);
        assert_eq!(retry.next_due_at(), Some(start + NOTE_END_RETRY_INTERVAL));
        assert!(!retry.is_offer_due(start + NOTE_END_RETRY_INTERVAL - Duration::from_nanos(1)));
        assert!(retry.is_offer_due(start + NOTE_END_RETRY_INTERVAL));

        retry.record_offer(start + NOTE_END_RETRY_INTERVAL, false);
        assert_eq!(retry.next_due_at(), None);
        assert!(!retry.is_offer_due(start + GIVE_UP_NOTE_ENDS_AFTER));
    }

    #[test]
    fn a_dropped_connection_is_finished_when_nothing_waits_or_the_time_is_up() {
        let start = Instant::now();
        let mut retry = NoteEndRetry::default();
        // One that is not dropped goes on, however long its ends wait.
        assert!(!retry.is_finished(start + GIVE_UP_NOTE_ENDS_AFTER, false));

        retry.start_give_up_timer(start);
        // A second drop does not give it more time.
        retry.start_give_up_timer(start + NOTE_END_RETRY_INTERVAL);
        assert!(retry.is_finished(start, false));
        assert!(!retry.is_finished(
            start + GIVE_UP_NOTE_ENDS_AFTER - Duration::from_nanos(1),
            true
        ));
        assert!(retry.is_finished(start + GIVE_UP_NOTE_ENDS_AFTER, true));
    }

    #[test]
    fn a_paused_retry_still_gives_up_in_time() {
        let start = Instant::now();
        let mut retry = NoteEndRetry::default();
        retry.record_offer(start, true);
        retry.start_give_up_timer(start);
        retry.pause_offers();
        assert!(!retry.is_offer_due(start + NOTE_END_RETRY_INTERVAL));
        assert_eq!(retry.next_due_at(), Some(start + GIVE_UP_NOTE_ENDS_AFTER));
    }
}
