//! The settings of a Session: its timers, error recovery and queue of events.

use std::error::Error as StdError;
use std::num::TryFromIntError;
use std::time::Duration;
use tutti_network_midi::SessionConfig;
use tutti_network_midi::config::{
    EventCapacity, IdleIntervalLimit, PendingTimeout, PingInterval, PingTimeout, RepeatDelay,
    RepeatTimeout, RetransmitRequestDelay,
};
use tutti_network_midi::ump_data::{Fec, IdleInterval, RetransmitBuffer, RetransmitRequestLimit};
use tutti_units::{OutOfRange, RangeChecked};

use super::Builder;
use crate::Error;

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
    /// The default is 2 s: M2-124 does not specify a value.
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
        self.ping_interval = interval;
        self
    }

    /// Sets how long a peer is silent before the Session is ended with a Bye for Timeout
    /// (M2-124 section 6.13).
    ///
    /// The default is 6 s: M2-124 does not specify a value.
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
        self.ping_timeout = timeout;
        self
    }

    /// Sets the delay between the repeats of an Invitation, Session Reset or Bye (M2-124 section
    /// 6.2).
    ///
    /// The default is 300 ms, [`RepeatDelay::MIN_RECOMMENDED`]: the low end of the delays section
    /// 6.2 recommends ("A delay between 300ms and 2 seconds is recommended."). The choice of that
    /// end is this builder's.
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
        self.repeat_delay = interval;
        self
    }

    /// Sets how long an Invitation, Session Reset or Bye is repeated before the endpoint gives
    /// up (M2-124 section 6.2). It is also how long [`crate::NetworkLink::close`] waits for each Bye
    /// Reply (section 6.16) before it returns. Dropping the link does not wait.
    ///
    /// The default is 5 s: M2-124 does not specify a value.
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
        self.repeat_timeout = timeout;
        self
    }

    /// Sets how long a Client waits for an Invitation Reply: Accepted after the Host said it was
    /// Pending, and how long a Host keeps an authentication request or a pending Invitation open (M2-124 section
    /// 6.4).
    ///
    /// The default is 60 s: M2-124 does not specify a value.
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
        self.pending_timeout = timeout;
        self
    }

    /// Sets how long after sending data the first Zero Length UMP Data Command follows
    /// (M2-124 section 7.2.1).
    ///
    /// The default is 300 ms, [`IdleInterval::MAX`]: the most section 7.2.1 allows for the first
    /// ("That first Zero Length UMP Data Command shall be sent within 300ms after the most recent
    /// UMP Data Command which had a non-zero length"; a shorter interval "should be used for
    /// timing-critical applications"). The choice of the maximum is this builder's.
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
        self.idle_interval = interval;
        self
    }

    /// Sets the interval past which the Zero Length UMP Data Commands of an idle period stop
    /// (M2-124 section 7.2.1 leaves it to the Sender).
    ///
    /// The default is 2 s: M2-124 does not specify a value.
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
        self.idle_interval_limit = limit;
        self
    }

    /// Sets how long a missing sequence number is waited for before a Retransmit Request asks
    /// for it (M2-124 section 7.2.3).
    ///
    /// The default is 10 ms, [`RetransmitRequestDelay::EXAMPLE`]: the delay section 7.2.3 gives as
    /// an example ("for example 10 milliseconds"). The choice of the example is this builder's.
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
        self.retransmit_request_delay = delay;
        self
    }

    /// Sets how many sequence numbers ahead of the expected one a command may be and still wait
    /// for the commands between; past it the gap is given up at once (M2-124 section 7.2.3).
    ///
    /// The default is 256: M2-124 does not specify a value.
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
        self.out_of_order_window = window;
        self
    }

    /// Sets how many Pings may be unanswered before the oldest is forgotten (M2-124 section
    /// 6.13).
    ///
    /// The default is 8: M2-124 does not specify a value.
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
        self.outstanding_pings = count;
        self
    }

    /// Sets whether, and how far, each new UMP Data Command carries earlier ones again
    /// (forward error correction, M2-124 section 7.2.2).
    ///
    /// The default is `None`, off, as in [`SessionConfig::new`]. M2-124 section 7.2.2 recommends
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
        self.fec = repeats;
        self
    }

    /// Sets whether this end answers Retransmit Requests, and how many sent UMP Data Commands
    /// it keeps to do so (M2-124 section 7.2.3).
    ///
    /// The default is `None`, off, as in [`SessionConfig::new`].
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
        self.retransmit_buffer = commands;
        self
    }

    /// Sets whether this end asks for missing commands, and how many Retransmit Requests it
    /// sends for one gap before giving it up as lost (M2-124 section 7.2.3).
    ///
    /// The default is `None`, off, as in [`SessionConfig::new`].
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
        self.retransmit_request_limit = requests;
        self
    }

    /// Sets how many events the Client or Host keeps for [`next_event`](crate::NetworkLink::next_event):
    /// its event queue, whose room is taken when the link is made. Each event is kept with the time
    /// it was queued.
    ///
    /// When the queue is full, a new event replaces the oldest queued one of the lowest rank, if
    /// that rank is no higher than its own. [`EventCapacity`] lists the ranks; MIDI packets rank
    /// lowest and are dropped.
    ///
    /// The default is 4096: M2-124 does not specify a value.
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
        self.event_capacity = events;
        self
    }

    /// The session settings, each checked against its type's range.
    pub(in crate::link) fn session(&self) -> Result<SessionConfig, Error> {
        Ok(SessionConfig::new(
            checked::<PingInterval>("ping_interval", self.ping_interval)?,
            checked::<PingTimeout>("ping_timeout", self.ping_timeout)?,
            checked::<RepeatTimeout>("repeat_timeout", self.repeat_timeout)?,
            checked::<PendingTimeout>("pending_timeout", self.pending_timeout)?,
            checked::<IdleIntervalLimit>("idle_interval_limit", self.idle_interval_limit)?,
            non_zero("out_of_order_window", self.out_of_order_window)?,
            non_zero("outstanding_pings", self.outstanding_pings)?,
        )
        .fec(
            self.fec
                .map(|repeats| checked::<Fec>("fec", repeats))
                .transpose()?,
        )
        .retransmit_buffer(
            self.retransmit_buffer
                .map(|commands| checked::<RetransmitBuffer>("retransmit_buffer", commands))
                .transpose()?,
        )
        .retransmit_request_limit(
            self.retransmit_request_limit
                .map(|requests| {
                    checked::<RetransmitRequestLimit>("retransmit_request_limit", requests)
                })
                .transpose()?,
        )
        .idle_interval(checked::<IdleInterval>(
            "idle_interval",
            self.idle_interval,
        )?)
        .retransmit_request_delay(checked::<RetransmitRequestDelay>(
            "retransmit_request_delay",
            self.retransmit_request_delay,
        )?)
        .repeat_delay(checked::<RepeatDelay>("repeat_delay", self.repeat_delay)?))
    }

    pub(super) fn events(&self) -> Result<EventCapacity, Error> {
        checked("event_capacity", self.event_capacity)
    }
}
