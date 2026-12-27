//! [`FailedPorts`]: the ports that did not work, and when to try them again.

use std::time::Duration;

use tutti_midi_os::{Error, Port};
use web_time::Instant;

use super::ports_and_connections::is_same;

/// The second wait before a port that failed is tried again, and the longest one. The first is
/// the same, or none if the port was gone for a moment.
pub(super) const RETRY_DELAY: Duration = Duration::from_secs(1);
pub(super) const MAX_RETRY_DELAY: Duration = Duration::from_secs(8);

/// A port that is there and did not work.
pub(super) struct FailedPort {
    pub(super) port: Port,
    pub(super) retry_delay: Duration,
    pub(super) retry_at: Instant,
    /// Why it could not be opened, until it is.
    pub(super) refusal: Option<Error>,
}

#[derive(Default)]
pub(super) struct FailedPorts(Vec<FailedPort>);

impl FailedPorts {
    /// Returns when to try the port again, or `None` if it did not fail.
    pub(super) fn find_retry(&self, port: &Port) -> Option<Instant> {
        let mut failed = self.0.iter();
        let failed = failed.find(|failed| is_same(&failed.port, port));
        failed.map(|failed| failed.retry_at)
    }

    /// Remembers that the port failed, and when to try it again.
    pub(super) fn add(&mut self, port: &Port, refusal: Option<Error>) -> &mut FailedPort {
        let index = self.0.iter().position(|failed| is_same(&failed.port, port));
        let old_delay = index.map(|index| self.0.remove(index).retry_delay);
        let retry_delay = old_delay.map_or(RETRY_DELAY, |delay| (delay * 2).min(MAX_RETRY_DELAY));
        let index = self.0.len();
        self.0.push(FailedPort {
            port: port.clone(),
            retry_delay,
            retry_at: Instant::now() + retry_delay,
            // One that is not found has just been unplugged.
            refusal: refusal.filter(|error| !matches!(error, Error::NotFound(_))),
        });
        &mut self.0[index]
    }

    /// Forgets the refusal of a port that is open now.
    pub(super) fn clear_refusal(&mut self, port: &Port) {
        let mut failed = self.0.iter_mut();
        if let Some(failed) = failed.find(|failed| is_same(&failed.port, port)) {
            failed.refusal = None;
        }
    }

    /// Lets the port begin with short waits again.
    pub(super) fn forget(&mut self, port: &Port) {
        self.0.retain(|failed| !is_same(&failed.port, port));
    }

    pub(super) fn retain(&mut self, is_kept: impl Fn(&Port) -> bool) {
        self.0.retain(|failed| is_kept(&failed.port));
    }

    /// Returns the ports that could not be opened, and why.
    pub(super) fn refusals(&self) -> impl Iterator<Item = (&Port, &Error)> {
        let failed = self.0.iter();
        failed.filter_map(|failed| Some((&failed.port, failed.refusal.as_ref()?)))
    }
}
