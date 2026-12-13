//! Works out when a sender produced each message from the JR Timestamps that arrive with it.
//!
//! A MIDI 2.0 sender can stamp messages with a 16-bit time that wraps every 2.097 s, and sends a
//! JR Clock message at least every 250 ms (M2-104 7.2.2). [`JrReceiver`] listens to those clock
//! messages together with the time each one arrived on your clock, then converts a JR Timestamp
//! into the time the message was sent plus the largest delay the connection has shown (its
//! jitter). Playing each message at its send time plus that jitter gives every message the same
//! delay.
//!
//! # Examples
//!
//! Three JR Clock messages 100 ms apart, then a message stamped 300 ms into the sender's clock
//! that arrives 5 ms later:
//!
//! ```
//! use tutti_midi_device::clock::{JrReceiver, Time};
//! use tutti_ump::{Instant, utility};
//!
//! let mut receiver = JrReceiver::new();
//! let start = Instant::from_micros(1_000_000);
//! // The sender counts `utility::Timestamp::RATE` (31 250) ticks a second: 3 125 ticks is 100 ms.
//! for step in 0..3u16 {
//!     let arrival = start + std::time::Duration::from_millis(100 * u64::from(step));
//!     receiver.jr_clock(utility::Timestamp::new(3_125 * step), arrival);
//! }
//! let arrival = start + std::time::Duration::from_millis(305);
//! let stamp = utility::Timestamp::new(9_375); // 300 ms
//! let Time::Sent { at, .. } = receiver.resolve(stamp, arrival) else {
//!     panic!("the clock is locked");
//! };
//! assert_eq!(at, start + std::time::Duration::from_millis(300));
//! ```
//!
//! # How the mapping works
//!
//! A sender's clock counts [`utility::Timestamp::RATE`] ticks a second in 16 bits, so it wraps
//! every 2.097 s, and a clock message arrives at least every 250 ms with the
//! jitter of the connection. The receiver keeps the last 32 clock
//! messages as pairs of (unwrapped sender time, arrival) and fits one line
//! through them:
//!
//! - **Drift** is the slope of a least-squares fit, used once the window spans
//!   1 s and while it stays within 1% of 1; otherwise the
//!   sender's clock is taken as exactly [`utility::Timestamp::RATE`], since a short span or heavy
//!   jitter would read jitter as drift.
//! - **Offset** is the line's lowest point: a message is never sent after it
//!   arrives, so the arrival nearest the line is the one with the least delay,
//!   and the line through it is the sender's clock on the host's.
//! - **Jitter** is how far the window's arrivals lie above that line, at most.
//!   A message arrives within it of its [`Time::Sent`] time, so a caller that
//!   renders at the send time plus the jitter renders each message at the same
//!   delay.
//!
//! The wrap is resolved against the line itself: a timestamp's 16 bits are
//! taken to be the sender time nearest the one the line gives at the arrival
//! of the message it times, which is right for a timestamp within half a wrap
//! (1.048 s) of it. A sender silent for 1.048 s is [`Lock::Lost`]: its
//! timestamps are not mapped, and the next clock message starts the window
//! over. A clock message ignored as late, and a restart of the window, are counted
//! ([`dropped`](JrReceiver::dropped), [`resyncs`](JrReceiver::resyncs)).
//!
//! The sender's count is a [`Frame`] of a clock at [`utility::Timestamp::RATE`], counted from one wrap in so
//! that the count nearest a timestamp ([`utility::Timestamp::to_frame_near`]) is never before frame 0; a span between
//! two counts is [`Samples`], and host time is [`Seconds`].

use std::time::Duration;

use tutti_ump::{Instant, utility};
use tutti_units::{Frame, Losses, Resyncs, Samples, Seconds};

mod fit;

use fit::slope;

/// The signed time from the sender's count `from` to its count `to`.
fn span(from: Frame, to: Frame) -> Seconds {
    match to.checked_samples_since(from) {
        Some(forward) => forward.to_seconds(utility::Timestamp::RATE),
        None => {
            let back = from.checked_samples_since(to).unwrap_or(Samples::ZERO);
            Seconds::ZERO - back.to_seconds(utility::Timestamp::RATE)
        }
    }
}

/// The count a sender's first clock message starts from: its 16 bits one wrap in.
fn seed(ticks: utility::Timestamp) -> Frame {
    Frame::new(u64::from(ticks.get())) + utility::Timestamp::WRAP
}

/// Whether a sender last heard at `since` is silent at `now`: the clock is [`LOST_AFTER`] old.
fn silent(since: Instant, now: Instant) -> bool {
    now.saturating_duration_since(since) > LOST_AFTER
}

/// How many JR Clock messages the fit keeps: 3.2 s of them at the 100 ms
/// cadence a sender may use, and 8 s at the 250 ms ceiling.
const WINDOW: usize = 32;

/// How long the window must span before its slope is taken as the sender's
/// drift.
const DRIFT_SPAN: Seconds = Seconds::new(1.0);

/// How long without a JR Clock message before the sender's clock is lost: half a wrap, rounded
/// down to the millisecond, the longest silence after which a timestamp is still unambiguous.
/// The spec's ceiling on the interval is 250 ms (M2-104 §7.2.2.1), so a sender that keeps it
/// never gets here.
const LOST_AFTER: Duration = Duration::from_millis(
    (utility::Timestamp::HALF_WRAP.get() as f64 / utility::Timestamp::RATE.get() * 1000.0) as u64,
);

/// How far from 1 a fitted slope may be (host seconds per sender second): 1%,
/// 10 000 ppm, thirty to a hundred times what a crystal drifts (tens to a few
/// hundred ppm), so a slope outside it is jitter over too short a span, not a
/// sender's drift. A sender beyond it is taken at slope 1: the window's spread
/// absorbs its drift, and the delay the jitter adds is bounded by about the
/// window's length times the drift.
const MAX_DRIFT: f64 = 0.01;

/// How long before its arrival a JR Clock may map: a clock older than the
/// silence that loses the clock is not live, so the line does not describe its
/// sender.
const STALE_AFTER: Duration = LOST_AFTER;

/// The least spread a window is taken to have when it judges a JR Clock off its
/// line: 1 ms, an allowance for a transport's arrival quantization (a USB MIDI
/// frame), not a figure of the specification. A window of one or two
/// readings has seen almost no jitter, so without it the ordinary shrinking of
/// a connection's delay reads as a clock that jumped, and restarts keep the
/// window too short to fit a drift.
const MIN_JITTER_TOLERANCE: Seconds = Seconds::new(0.001);

/// How much a [`JrReceiver`] knows about a sender's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Lock {
    /// No JR Clock message has arrived yet; play each message as soon as it arrives
    /// (M2-104 7.2.2.3).
    Waiting,
    /// JR Clock messages are arriving, so timestamps can be converted.
    Locked,
    /// The sender has been silent for 1.048 s (half a wrap, rounded down to the millisecond), so
    /// its clock is no longer trusted; timestamps are not converted until a clock message arrives
    /// again.
    Lost,
}

/// Why a JR Timestamp could not be converted to a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Unmapped {
    /// No JR Clock message has been received from this sender.
    NoClock,
    /// The sender's clock has been silent too long ([`Lock::Lost`]).
    ClockLost,
    /// There is no JR Timestamp to convert: none has arrived, or the last is older than 1.048 s
    /// (half a wrap), which is too old for its wrap to be told.
    NoTimestamp,
    /// The converted time cannot be represented as an `Instant`.
    OutOfRange,
}

/// The time of a message that a JR Timestamp precedes, on your clock.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use = "an `Arrival` outcome means the message keeps its arrival time"]
#[non_exhaustive]
pub enum Time {
    /// The instant the sender sent the message, on your clock; never after the message
    /// arrived.
    Sent {
        /// When the message was sent.
        at: Instant,
        /// How far above the line the window's arrivals lie, at most: the
        /// delay that renders every message after its arrival, if the jitter
        /// holds.
        jitter: Seconds,
    },
    /// The timestamp could not be converted: use the message's arrival time.
    Arrival(Unmapped),
}

impl Time {
    /// When to render the message: the send time plus the jitter, or `arrival`
    /// where the timestamp was not mapped.
    #[must_use]
    pub fn render_at(self, arrival: Instant) -> Instant {
        match self {
            // `jitter` is a spread of arrivals over the window, seconds at
            // most, so the sum is past `Instant`'s range only for an `at` that
            // is already at its end, where `at` is kept.
            Self::Sent { at, jitter } => Duration::try_from_secs_f64(jitter.get())
                .ok()
                .and_then(|jitter| at.checked_add(jitter))
                .unwrap_or(at),
            Self::Arrival(_) => arrival,
        }
    }
}

/// One JR Clock message: the sender's count, unwrapped, and when it arrived, in seconds from
/// the receiver's origin.
#[derive(Clone, Copy, Debug)]
struct Reading {
    ticks: Frame,
    at: Seconds,
}

/// The last [`WINDOW`] readings, oldest first.
#[derive(Clone, Debug)]
struct Window {
    readings: [Reading; WINDOW],
    len: usize,
    /// Where the oldest reading is.
    start: usize,
}

impl Window {
    const fn new() -> Self {
        Self {
            readings: [Reading {
                ticks: Frame::ZERO,
                at: Seconds::ZERO,
            }; WINDOW],
            len: 0,
            start: 0,
        }
    }

    fn clear(&mut self) {
        self.len = 0;
        self.start = 0;
    }

    /// Adds `reading` as the newest, dropping the oldest when the window is full.
    fn push(&mut self, reading: Reading) {
        if self.len == WINDOW {
            self.start = (self.start + 1) % WINDOW;
            self.len -= 1;
        }
        self.readings[(self.start + self.len) % WINDOW] = reading;
        self.len += 1;
    }

    fn newest(&self) -> Option<Reading> {
        (self.len > 0).then(|| self.readings[(self.start + self.len - 1) % WINDOW])
    }

    fn iter(&self) -> impl Iterator<Item = Reading> + Clone + '_ {
        (0..self.len).map(|i| self.readings[(self.start + i) % WINDOW])
    }
}

/// Converts a sender's JR Timestamps to times on your clock.
///
/// Pass it each JR Clock message ([`jr_clock`](Self::jr_clock)) and JR Timestamp
/// ([`jr_timestamp`](Self::jr_timestamp)) with its arrival time, then ask for a message's send
/// time with [`resolve_held`](Self::resolve_held) or [`resolve`](Self::resolve). See the module
/// for an example.
#[derive(Clone, Debug)]
pub struct JrReceiver {
    window: Window,
    /// The instant the readings' seconds are counted from: the first
    /// arrival.
    origin: Option<Instant>,
    /// When the last clock message arrived, for the silence.
    last_heard: Option<Instant>,
    /// The line the window fits, kept until the window changes.
    fit: Option<Line>,
    /// The last JR Timestamp and its arrival: it times every message after it
    /// until the next.
    stamp: Option<(utility::Timestamp, Instant)>,
    /// The JR Clock messages ignored because they were not after the last one.
    late: Losses,
    /// The times the window started over.
    resyncs: Resyncs,
}

impl Default for JrReceiver {
    fn default() -> Self {
        Self::new()
    }
}

/// The line the window fits: host seconds = `slope` * sender seconds from
/// `ticks0` + `offset`.
#[derive(Clone, Copy, Debug)]
struct Line {
    ticks0: Frame,
    slope: f64,
    offset: Seconds,
    jitter: Seconds,
}

impl JrReceiver {
    /// Creates a receiver that has not yet received a JR Clock message.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            window: Window::new(),
            origin: None,
            last_heard: None,
            fit: None,
            stamp: None,
            late: Losses::ZERO,
            resyncs: Resyncs::new(0),
        }
    }

    /// Forgets everything learned about the sender's clock, as if no JR Clock message had
    /// arrived; use it when the sender reconnects. The [`dropped`](Self::dropped) and
    /// [`resyncs`](Self::resyncs) counts are kept.
    pub fn reset(&mut self) {
        *self = Self {
            late: self.late,
            resyncs: self.resyncs,
            ..Self::new()
        };
    }

    /// Returns how many JR Clock messages were ignored because they were not later than the one
    /// before: they arrived out of order or twice. JR Clock time only moves forward apart from its
    /// 16-bit wrap (M2-104 7.2.2.1). The count covers the life of the receiver.
    #[must_use]
    pub const fn dropped(&self) -> Losses {
        self.late
    }

    /// Returns how many times the receiver discarded what it had learned and started again from
    /// the next JR Clock message. It does so after a silence of more than 1.048 s (half a wrap)
    /// or when a clock message does not fit the line learned so far, as happens when a sender's
    /// clock restarts or jumps. No message is lost by this.
    #[must_use]
    pub const fn resyncs(&self) -> Resyncs {
        self.resyncs
    }

    /// Returns how much the receiver knows about the sender's clock at `now`.
    pub fn lock(&self, now: Instant) -> Lock {
        match self.last_heard {
            None => Lock::Waiting,
            Some(at) if silent(at, now) => Lock::Lost,
            Some(_) => Lock::Locked,
        }
    }

    /// Records a JR Clock message with Sender Clock Time `ticks` that arrived at `arrival`
    /// (M2-104 7.2.2.1).
    ///
    /// A clock message that is not later than the previous one is ignored and counted in
    /// [`dropped`](Self::dropped); one that makes the receiver start again is counted in
    /// [`resyncs`](Self::resyncs).
    pub fn jr_clock(&mut self, ticks: utility::Timestamp, arrival: Instant) {
        let mut restarted = false;
        let mut unwrapped = seed(ticks);
        let mut late = false;
        match self.last_heard {
            None => {}
            Some(at) if silent(at, arrival) => {
                // The wrap count of a clock heard after this long is unknown.
                self.restart();
                restarted = true;
            }
            Some(_) => {
                // The count nearest the newest: a step under half a wrap, because the silence is.
                let newest = self.window.newest().map(|r| r.ticks);
                unwrapped = newest.map_or(unwrapped, |newest| ticks.to_frame_near(newest));
                if self.off_line(unwrapped, arrival) {
                    self.restart();
                    unwrapped = seed(ticks);
                    restarted = true;
                } else {
                    late = newest.is_some_and(|newest| unwrapped <= newest);
                }
            }
        }
        if late {
            self.late += Losses::lost(1);
            return;
        }
        if restarted {
            self.resyncs = Resyncs::new(self.resyncs.get().saturating_add(1));
        }
        let origin = *self.origin.get_or_insert(arrival);
        self.window.push(Reading {
            ticks: unwrapped,
            at: seconds_from(origin, arrival),
        });
        self.last_heard = Some(arrival);
        self.fit = self.fit_window();
    }

    /// Empties the window, keeping the origin of its seconds.
    fn restart(&mut self) {
        self.window.clear();
        self.fit = None;
        self.stamp = None;
    }

    /// Whether a clock of unwrapped sender count `ticks` that arrived at
    /// `arrival` cannot come from the sender the window describes: its send
    /// time on the line is after its arrival by more than the window's jitter
    /// (at least [`MIN_JITTER_TOLERANCE`]) and a tick (a message is not heard
    /// before it is sent, the jitter bounds how much earlier than the line an
    /// arrival has been, and a tick is the sender's rounding), or is more than
    /// [`STALE_AFTER`] before it (older than a live clock).
    fn off_line(&self, ticks: Frame, arrival: Instant) -> bool {
        let (Some(origin), Some(line)) = (self.origin, self.fit) else {
            return false;
        };
        let sent = span(line.ticks0, ticks) * line.slope + line.offset;
        let age = seconds_from(origin, arrival) - sent;
        age + line.jitter.max(MIN_JITTER_TOLERANCE) + utility::Timestamp::new(1).seconds()
            < Seconds::ZERO
            || age > Seconds::new(STALE_AFTER.as_secs_f64())
    }

    /// Records a JR Timestamp (M2-104 7.2.2.2) of Sender Clock Timestamp `ticks` that arrived at
    /// `arrival`. It applies to every message that follows, until the next JR Timestamp; read it
    /// back with [`resolve_held`](Self::resolve_held).
    pub fn jr_timestamp(&mut self, ticks: utility::Timestamp, arrival: Instant) {
        self.stamp = Some((ticks, arrival));
    }

    /// Returns the send time of a message that arrived at `arrival`, using the latest JR Timestamp
    /// recorded with [`jr_timestamp`](Self::jr_timestamp).
    ///
    /// A timestamp more than 1.048 s old is not used because its 16-bit wrap can no longer be
    /// told, and one recorded before the sender's clock restarted is discarded.
    pub fn resolve_held(&self, arrival: Instant) -> Time {
        match self.stamp {
            Some((ticks, at)) if !silent(at, arrival) => self.resolve(ticks, arrival),
            _ => Time::Arrival(Unmapped::NoTimestamp),
        }
    }

    /// Like [`resolve_held`](Self::resolve_held), but with the JR Timestamp `ticks` you supply
    /// instead of the latest one recorded. `arrival` is when the message arrived.
    pub fn resolve(&self, ticks: utility::Timestamp, arrival: Instant) -> Time {
        match self.lock(arrival) {
            Lock::Waiting => return Time::Arrival(Unmapped::NoClock),
            Lock::Lost => return Time::Arrival(Unmapped::ClockLost),
            Lock::Locked => {}
        }
        let (Some(origin), Some(line)) = (self.origin, self.fit) else {
            return Time::Arrival(Unmapped::NoClock);
        };
        // The count the line gives at the arrival, and the timestamp's count nearest it.
        let elapsed = (seconds_from(origin, arrival) - line.offset) / line.slope;
        let running = line.ticks0 + elapsed.to_samples(utility::Timestamp::RATE);
        let sender = ticks.to_frame_near(running);
        let host = span(line.ticks0, sender) * line.slope + line.offset;
        let sent = instant_at(origin, host).map(|at| at.min(arrival));
        match sent {
            Some(at) => Time::Sent {
                at,
                jitter: line.jitter,
            },
            None => Time::Arrival(Unmapped::OutOfRange),
        }
    }

    /// The line through the window: `None` while it is empty.
    fn fit_window(&self) -> Option<Line> {
        let first = self.window.iter().next()?;
        let x = |r: Reading| span(first.ticks, r.ticks);
        let span_of_window = self.window.iter().last().map_or(Seconds::ZERO, x);
        let fitted = slope(self.window.iter().map(|r| (x(r), r.at)));
        let slope = match fitted {
            Some(fitted) if span_of_window >= DRIFT_SPAN && (fitted - 1.0).abs() <= MAX_DRIFT => {
                fitted
            }
            _ => 1.0,
        };
        let mut low = Seconds::new(f64::INFINITY);
        let mut high = Seconds::new(f64::NEG_INFINITY);
        for r in self.window.iter() {
            let offset = r.at - x(r) * slope;
            low = low.min(offset);
            high = high.max(offset);
        }
        Some(Line {
            ticks0: first.ticks,
            slope,
            offset: low,
            jitter: high - low,
        })
    }
}

/// Seconds from `origin` to `at`, negative before it.
fn seconds_from(origin: Instant, at: Instant) -> Seconds {
    match at.checked_duration_since(origin) {
        Some(after) => Seconds::new(after.as_secs_f64()),
        None => Seconds::new(-origin.duration_since(at).as_secs_f64()),
    }
}

/// The instant `seconds` after `origin`, `None` where it is not one.
fn instant_at(origin: Instant, seconds: Seconds) -> Option<Instant> {
    if seconds.get() >= 0.0 {
        origin.checked_add(Duration::try_from_secs_f64(seconds.get()).ok()?)
    } else {
        origin.checked_sub(Duration::try_from_secs_f64(-seconds.get()).ok()?)
    }
}

#[cfg(test)]
mod tests;
