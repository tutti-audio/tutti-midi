//! The settings of a Session: its timers, error recovery and queue of events.

use std::error::Error as StdError;
use std::num::TryFromIntError;
use std::time::Duration;
use tutti_network_midi::SessionConfig;
use tutti_network_midi::config::EventCapacity;
use tutti_network_midi::ump_data::{Fec, RetransmitBuffer, RetransmitRequestLimit};
use tutti_units::{OutOfRange, RangeChecked};

use super::Builder;
use crate::Error;
#[cfg(doc)]
use tutti_network_midi::config::{RepeatDelay, RetransmitRequestDelay};
#[cfg(doc)]
use tutti_network_midi::ump_data::IdleInterval;

/// `raw` as the range-checked `T` of `setting`, or an [`Error::InvalidInput`] that names the
/// setting and `T`'s range and keeps the type's own error as its source.
pub(super) fn checked<T>(setting: &'static str, raw: T::Raw) -> Result<T, Error>
where
    T: RangeChecked + TryFrom<T::Raw, Error = OutOfRange<T>> + 'static,
    OutOfRange<T>: StdError + Send + Sync,
{
    T::try_from(raw).map_err(|source| Error::refused(setting, T::RANGE, source))
}

/// `raw` as the `NonZero` type `N` of `setting`, or an [`Error::InvalidInput`] that names the
/// setting and keeps the conversion's error as its source.
pub(super) fn non_zero<N, R>(setting: &'static str, raw: R) -> Result<N, Error>
where
    N: TryFrom<R, Error = TryFromIntError>,
{
    N::try_from(raw).map_err(|source| Error::refused(setting, "at least 1", source))
}

impl Builder {
    /// Sets how long a peer is silent before a Ping is sent (M2-124 section 6.13).
    ///
    /// The default is 2 s, that of [`SessionConfig::default`].
    ///
    /// Must be between 1 ms and 1 h.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().ping_interval(Duration::ZERO).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "ping_interval", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn ping_interval(mut self, interval: Duration) -> Self {
        self.ping_interval = Some(interval);
        self
    }

    /// Sets how long a peer is silent before the Session is ended with a Bye for Timeout
    /// (M2-124 section 6.13).
    ///
    /// The default is 6 s, that of [`SessionConfig::default`].
    ///
    /// Must be between 1 ms and 1 h.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().ping_timeout(Duration::ZERO).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "ping_timeout", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn ping_timeout(mut self, timeout: Duration) -> Self {
        self.ping_timeout = Some(timeout);
        self
    }

    /// Sets the delay between the repeats of an Invitation, Session Reset or Bye (M2-124 section
    /// 6.2).
    ///
    /// The default is 300 ms, [`RepeatDelay::MIN_RECOMMENDED`]: the low end of the delays section
    /// 6.2 recommends ("A delay between 300ms and 2 seconds is recommended."). It is that of
    /// [`SessionConfig::default`].
    ///
    /// Must be between 1 ms and 1 h.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().repeat_delay(Duration::ZERO).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "repeat_delay", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn repeat_delay(mut self, interval: Duration) -> Self {
        self.repeat_delay = Some(interval);
        self
    }

    /// Sets how long an Invitation, Session Reset or Bye is repeated before the endpoint gives up
    /// (M2-124 section 6.2). It is also how long [`crate::NetworkLink::close`] waits for each Bye
    /// Reply (section 6.16) before it returns. Dropping the link does not wait.
    ///
    /// The default is 5 s, that of [`SessionConfig::default`].
    ///
    /// Must be between 1 ms and 1 h.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().repeat_timeout(Duration::ZERO).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "repeat_timeout", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn repeat_timeout(mut self, timeout: Duration) -> Self {
        self.repeat_timeout = Some(timeout);
        self
    }

    /// Sets how long a Client waits for an Invitation Reply: Accepted after the Host said it was
    /// Pending, and how long a Host keeps an authentication request or a pending Invitation open
    /// (M2-124 section 6.4).
    ///
    /// The default is 60 s, that of [`SessionConfig::default`].
    ///
    /// Must be between 1 ms and 1 h.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().pending_timeout(Duration::ZERO).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "pending_timeout", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn pending_timeout(mut self, timeout: Duration) -> Self {
        self.pending_timeout = Some(timeout);
        self
    }

    /// Sets how long after sending data the first Zero Length UMP Data Command follows
    /// (M2-124 section 7.2.1).
    ///
    /// The default is 300 ms, [`IdleInterval::MAX`]: the most section 7.2.1 allows for the first
    /// ("That first Zero Length UMP Data Command shall be sent within 300ms after the most recent
    /// UMP Data Command which had a non-zero length"; a shorter interval "should be used for
    /// timing-critical applications"). It is that of
    /// [`SessionConfig::default`].
    ///
    /// Must be between 1 ms and 300 ms.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().idle_interval(Duration::ZERO).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "idle_interval", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn idle_interval(mut self, interval: Duration) -> Self {
        self.idle_interval = Some(interval);
        self
    }

    /// Sets the interval past which the Zero Length UMP Data Commands of an idle period stop
    /// (M2-124 section 7.2.1 leaves it to the Sender).
    ///
    /// The default is 2 s, that of [`SessionConfig::default`].
    ///
    /// Must be between 1 ms and 1 h.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().idle_interval_limit(Duration::ZERO).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "idle_interval_limit", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn idle_interval_limit(mut self, limit: Duration) -> Self {
        self.idle_interval_limit = Some(limit);
        self
    }

    /// Sets how long a missing sequence number is waited for before a Retransmit Request asks
    /// for it (M2-124 section 7.2.3).
    ///
    /// The default is 10 ms, [`RetransmitRequestDelay::EXAMPLE`]: the delay section 7.2.3 gives as
    /// an example ("for example 10 milliseconds"). It is that of
    /// [`SessionConfig::default`].
    ///
    /// Must be between 1 ms and 1 h.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().retransmit_request_delay(Duration::ZERO).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "retransmit_request_delay", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn retransmit_request_delay(mut self, delay: Duration) -> Self {
        self.retransmit_request_delay = Some(delay);
        self
    }

    /// Sets how many sequence numbers ahead of the expected one a command may be and still wait
    /// for the commands between; past it the gap is given up at once (M2-124 section 7.2.3).
    ///
    /// The default is 256, that of [`SessionConfig::default`].
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().out_of_order_window(0).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "out_of_order_window", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn out_of_order_window(mut self, window: u16) -> Self {
        self.out_of_order_window = Some(window);
        self
    }

    /// Sets how many Pings may be unanswered before the oldest is forgotten (M2-124 section
    /// 6.13).
    ///
    /// The default is 8, that of [`SessionConfig::default`].
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().outstanding_pings(0).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "outstanding_pings", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn outstanding_pings(mut self, count: usize) -> Self {
        self.outstanding_pings = Some(count);
        self
    }

    /// Sets whether, and how far, each new UMP Data Command carries earlier ones again
    /// (forward error correction, M2-124 section 7.2.2).
    ///
    /// The default is `None`, off, as in [`SessionConfig::default`]. M2-124 section 7.2.2 recommends
    /// two repeats where it is on.
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().fec(Some(0)).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "fec", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn fec(mut self, repeats: Option<u8>) -> Self {
        self.fec = Some(repeats);
        self
    }

    /// Sets whether this end answers Retransmit Requests, and how many sent UMP Data Commands
    /// it keeps to do so (M2-124 section 7.2.3).
    ///
    /// The default is `None`, off, as in [`SessionConfig::default`].
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().retransmit_buffer(Some(0)).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "retransmit_buffer", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn retransmit_buffer(mut self, commands: Option<usize>) -> Self {
        self.retransmit_buffer = Some(commands);
        self
    }

    /// Sets whether this end asks for missing commands, and how many Retransmit Requests it
    /// sends for one gap before giving it up as lost (M2-124 section 7.2.3).
    ///
    /// The default is `None`, off, as in [`SessionConfig::default`].
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().retransmit_request_limit(Some(0)).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "retransmit_request_limit", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn retransmit_request_limit(mut self, requests: Option<u8>) -> Self {
        self.retransmit_request_limit = Some(requests);
        self
    }

    /// Sets how many events the Client or Host keeps for
    /// [`next_event`](crate::NetworkLink::next_event): its event queue, whose room is taken when
    /// the link is made. Each event is kept with the time it was queued.
    ///
    /// When the queue is full, a new event replaces the oldest queued one of the lowest rank, if
    /// that rank is no higher than its own. [`EventCapacity`] lists the ranks; MIDI packets rank
    /// lowest and are dropped.
    ///
    /// The default is 4096, that of [`EventCapacity::default`].
    ///
    /// # Examples
    ///
    /// A value out of range is refused when the Client is made, before anything is sent:
    ///
    /// ```
    /// use tutti_network_midi_udp::{Builder, Error};
    /// use tutti_network_midi_udp::tutti_network_midi::EndpointIdentity;
    ///
    /// let identity = EndpointIdentity::new("Laptop", "LAPTOP-1")?;
    /// let refused = Builder::new().event_capacity(0).connect("192.168.1.20:5673", identity);
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "event_capacity", .. })));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn event_capacity(mut self, events: usize) -> Self {
        self.event_capacity = Some(events);
        self
    }

    /// The session settings, each one given checked against its type's range, over
    /// [`SessionConfig::default`].
    pub(in crate::link) fn session(&self) -> Result<SessionConfig, Error> {
        let mut config = SessionConfig::default();
        config = set(config, "ping_interval", self.ping_interval, |c, v| {
            c.ping_interval(v)
        })?;
        config = set(config, "ping_timeout", self.ping_timeout, |c, v| {
            c.ping_timeout(v)
        })?;
        config = set(config, "repeat_delay", self.repeat_delay, |c, v| {
            c.repeat_delay(v)
        })?;
        config = set(config, "repeat_timeout", self.repeat_timeout, |c, v| {
            c.repeat_timeout(v)
        })?;
        config = set(config, "pending_timeout", self.pending_timeout, |c, v| {
            c.pending_timeout(v)
        })?;
        config = set(config, "idle_interval", self.idle_interval, |c, v| {
            c.idle_interval(v)
        })?;
        config = set(
            config,
            "idle_interval_limit",
            self.idle_interval_limit,
            |c, v| c.idle_interval_limit(v),
        )?;
        config = set(
            config,
            "retransmit_request_delay",
            self.retransmit_request_delay,
            |c, v| c.retransmit_request_delay(v),
        )?;
        if let Some(window) = self.out_of_order_window {
            config = config.out_of_order_window(non_zero("out_of_order_window", window)?);
        }
        if let Some(pings) = self.outstanding_pings {
            config = config.outstanding_pings(non_zero("outstanding_pings", pings)?);
        }
        if let Some(fec) = self.fec {
            config = config.fec(fec.map(|raw| checked::<Fec>("fec", raw)).transpose()?);
        }
        if let Some(buffer) = self.retransmit_buffer {
            config = config.retransmit_buffer(
                buffer
                    .map(|raw| checked::<RetransmitBuffer>("retransmit_buffer", raw))
                    .transpose()?,
            );
        }
        if let Some(limit) = self.retransmit_request_limit {
            config = config.retransmit_request_limit(
                limit
                    .map(|raw| checked::<RetransmitRequestLimit>("retransmit_request_limit", raw))
                    .transpose()?,
            );
        }
        Ok(config)
    }

    pub(super) fn events(&self) -> Result<EventCapacity, Error> {
        self.event_capacity.map_or_else(
            || Ok(EventCapacity::default()),
            |events| checked("event_capacity", events),
        )
    }
}

/// `config` with `raw`, checked as `T`, put in by `put`; unchanged where `raw` is `None`.
fn set<T>(
    config: SessionConfig,
    setting: &'static str,
    raw: Option<T::Raw>,
    put: impl FnOnce(SessionConfig, T) -> SessionConfig,
) -> Result<SessionConfig, Error>
where
    T: RangeChecked + TryFrom<T::Raw, Error = OutOfRange<T>> + 'static,
    OutOfRange<T>: StdError + Send + Sync,
{
    Ok(match raw {
        Some(raw) => put(config, checked(setting, raw)?),
        None => config,
    })
}
