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
    pub(super) open_error: Option<Error>,
}

#[derive(Default)]
pub(super) struct FailedPorts(Vec<FailedPort>);

impl FailedPorts {
    /// Returns when to try the port again, or `None` if it did not fail.
    pub(super) fn find_retry_time(&self, port: &Port) -> Option<Instant> {
        let mut failed_port = self.0.iter();
        let failed_port = failed_port.find(|failed_port| is_same(&failed_port.port, port));
        failed_port.map(|failed_port| failed_port.retry_at)
    }

    /// Remembers that the port failed at `now`, and when to try it again.
    pub(super) fn add(
        &mut self,
        port: &Port,
        open_error: Option<Error>,
        now: Instant,
    ) -> &mut FailedPort {
        let index = self
            .0
            .iter()
            .position(|failed_port| is_same(&failed_port.port, port));
        let old_delay = index.map(|index| self.0.remove(index).retry_delay);
        let retry_delay = old_delay.map_or(RETRY_DELAY, |delay| (delay * 2).min(MAX_RETRY_DELAY));
        let index = self.0.len();
        self.0.push(FailedPort {
            port: port.clone(),
            retry_delay,
            retry_at: now + retry_delay,
            // One that is not found has just been unplugged.
            open_error: open_error.filter(|error| !matches!(error, Error::NotFound(_))),
        });
        &mut self.0[index]
    }

    /// Forgets why a port that is open now could not be opened.
    pub(super) fn clear_open_error(&mut self, port: &Port) {
        let mut failed_port = self.0.iter_mut();
        if let Some(failed_port) = failed_port.find(|failed_port| is_same(&failed_port.port, port))
        {
            failed_port.open_error = None;
        }
    }

    /// Lets the port begin with short waits again.
    pub(super) fn reset_retry_delay(&mut self, port: &Port) {
        self.0
            .retain(|failed_port| !is_same(&failed_port.port, port));
    }

    pub(super) fn retain(&mut self, is_kept: impl Fn(&Port) -> bool) {
        self.0.retain(|failed_port| is_kept(&failed_port.port));
    }

    /// Returns the ports that could not be opened, and why.
    pub(super) fn open_errors(&self) -> impl Iterator<Item = (&Port, &Error)> {
        let failed_port = self.0.iter();
        failed_port
            .filter_map(|failed_port| Some((&failed_port.port, failed_port.open_error.as_ref()?)))
    }
}
