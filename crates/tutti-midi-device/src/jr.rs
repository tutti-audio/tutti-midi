//! The receiver side of JR Timestamps: [`JrReceiver`] turns a sender's JR Clock
//! messages, with the instants they arrived at, into the sender-to-host time
//! map, and a JR Timestamp into the host time of the message it precedes
//! (M2-104 §7.2.2).
//!
//! A sender's clock counts [`utility::Timestamp::RATE`] ticks a second in 16 bits, so it wraps
//! every 2.097 s, and a clock message arrives at least every 250 ms with the
//! jitter of the connection. The receiver keeps the last [`WINDOW`] clock
//! messages as pairs of (unwrapped sender time, arrival) and fits one line
//! through them:
//!
//! - **Drift** is the slope of a least-squares fit, used once the window spans
//!   [`DRIFT_SPAN`] and while it stays within [`MAX_DRIFT`] of 1; otherwise the
//!   sender's clock is taken as exactly [`utility::Timestamp::RATE`], since a short span or heavy
//!   jitter would read jitter as drift.
//! - **Offset** is the line's lowest point: a message is never sent after it
//!   arrives, so the arrival nearest the line is the one with the least delay,
//!   and the line through it is the sender's clock on the host's.
//! - **Jitter** is how far the window's arrivals lie above that line, at most.
//!   A message arrives within it of its [`JrTime::Sent`] time, so a caller that
//!   renders at the send time plus the jitter renders each message at the same
//!   delay.
//!
//! The wrap is resolved against the line itself: a timestamp's 16 bits are
//! taken to be the sender time nearest the one the line gives at the arrival
//! of the message it times, which is right for a timestamp within half a wrap
//! (1.048 s) of it. A sender silent for [`LOST_AFTER`] is [`JrLock::Lost`]: its
//! timestamps are not mapped, and the next clock message starts the window
//! over. A clock message ignored as late, and a restart of the window, are counted
//! ([`dropped`](JrReceiver::dropped), [`restarts`](JrReceiver::restarts)).
//!
//! The sender's count is a [`Frame`] of a clock at [`utility::Timestamp::RATE`], counted from one wrap in so
//! that the count nearest a timestamp ([`utility::Timestamp::near`]) is never before frame 0; a span between
//! two counts is [`Samples`], and host time is [`Seconds`].

use std::time::Duration;

use web_time::Instant;

use tutti_ump::utility;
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

/// Where a receiver is with a sender's clock, at an instant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum JrLock {
    /// No JR Clock message has been heard: a message is rendered as soon as it
    /// arrives (M2-104 §7.2.2.3).
    Waiting,
    /// The last JR Clock message is recent enough that a timestamp is mapped.
    Locked,
    /// The sender has been silent for 1.048 s (half a wrap, rounded down to the millisecond): a
    /// timestamp is not mapped until the clock is heard again.
    Lost,
}

/// Why a JR Timestamp has no host time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Unmapped {
    /// The sender's clock was never heard.
    NoClock,
    /// The sender's clock was heard, and not lately ([`JrLock::Lost`]).
    ClockLost,
    /// There is no JR Timestamp to map: none was heard, or the last is older
    /// than 1.048 s (half a wrap), which is too old for its wrap to be told.
    NoTimestamp,
    /// The mapped time cannot be an `Instant`.
    OutOfRange,
}

/// The host time of a message a JR Timestamp precedes.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use = "an `Arrival` outcome means the message keeps its arrival time"]
#[non_exhaustive]
pub enum JrTime {
    /// The instant the sender sent the message at, on the host's clock, never
    /// after the message arrived.
    Sent {
        /// When the message was sent.
        at: Instant,
        /// How far above the line the window's arrivals lie, at most: the
        /// delay that renders every message after its arrival, if the jitter
        /// holds.
        jitter: Seconds,
    },
    /// The timestamp cannot be mapped: the message is placed at its arrival.
    Arrival(Unmapped),
}

impl JrTime {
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

/// What a JR Clock message did to the receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[must_use]
#[non_exhaustive]
pub enum ClockHeard {
    /// It joined the window.
    Taken,
    /// It came after a silence of more than 1.048 s (half a wrap), or does not fit the line
    /// the window holds (it maps after its arrival by more than the window's
    /// jitter, or more than 1.048 s before it, as a sender whose clock
    /// restarted or jumped does): the window started over with it.
    Restarted,
    /// Its time is not after the last one's (it was reordered, or sent twice):
    /// it is ignored. A clock is monotonic but for the wrap (M2-104 §7.2.2.1).
    /// A sender whose clock steps back by under a second keeps being ignored
    /// until its clock passes the last one's or the silence reaches 1.048 s,
    /// when the window restarts.
    Late,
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

/// A sender's clock on the host's; see the module.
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
    /// The clock messages ignored as [late](ClockHeard::Late).
    late: Losses,
    /// The windows [restarted](ClockHeard::Restarted).
    restarts: Resyncs,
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
    /// A receiver that has heard no clock.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            window: Window::new(),
            origin: None,
            last_heard: None,
            fit: None,
            stamp: None,
            late: Losses::ZERO,
            restarts: Resyncs::new(0),
        }
    }

    /// Forgets the sender's clock: the state of one never heard. The counts of
    /// [dropped](Self::dropped) clocks and [restarts](Self::restarts) stay.
    pub fn reset(&mut self) {
        *self = Self {
            late: self.late,
            restarts: self.restarts,
            ..Self::new()
        };
    }

    /// The JR Clock messages ignored as [`ClockHeard::Late`], each [lost](Losses::lost),
    /// since the receiver was made.
    #[must_use]
    pub const fn dropped(&self) -> Losses {
        self.late
    }

    /// The times the window started over ([`ClockHeard::Restarted`]) since the receiver was
    /// made: a clock map set again on a reading, never a lost message.
    #[must_use]
    pub const fn restarts(&self) -> Resyncs {
        self.restarts
    }

    /// Where the receiver is with the sender's clock at `now`.
    pub fn lock(&self, now: Instant) -> JrLock {
        match self.last_heard {
            None => JrLock::Waiting,
            Some(at) if silent(at, now) => JrLock::Lost,
            Some(_) => JrLock::Locked,
        }
    }

    /// Takes a JR Clock message of sender time `ticks` that arrived at
    /// `arrival`.
    pub fn clock(&mut self, ticks: utility::Timestamp, arrival: Instant) -> ClockHeard {
        let mut heard = ClockHeard::Taken;
        let mut unwrapped = seed(ticks);
        let mut late = false;
        match self.last_heard {
            None => {}
            Some(at) if silent(at, arrival) => {
                // The wrap count of a clock heard after this long is unknown.
                self.restart();
                heard = ClockHeard::Restarted;
            }
            Some(_) => {
                // The count nearest the newest: a step under half a wrap, because the silence is.
                let newest = self.window.newest().map(|r| r.ticks);
                unwrapped = newest.map_or(unwrapped, |newest| ticks.near(newest));
                if self.off_line(unwrapped, arrival) {
                    self.restart();
                    unwrapped = seed(ticks);
                    heard = ClockHeard::Restarted;
                } else {
                    late = newest.is_some_and(|newest| unwrapped <= newest);
                }
            }
        }
        if late {
            self.late += Losses::lost(1);
            return ClockHeard::Late;
        }
        if heard == ClockHeard::Restarted {
            self.restarts = Resyncs::new(self.restarts.get().saturating_add(1));
        }
        let origin = *self.origin.get_or_insert(arrival);
        self.window.push(Reading {
            ticks: unwrapped,
            at: seconds_from(origin, arrival),
        });
        self.last_heard = Some(arrival);
        self.fit = self.fit_window();
        heard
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

    /// Takes a JR Timestamp of sender time `ticks` that arrived at `arrival`: it
    /// times the messages after it, until the next ([`resolve_held`](Self::resolve_held)).
    pub fn timestamp(&mut self, ticks: utility::Timestamp, arrival: Instant) {
        self.stamp = Some((ticks, arrival));
    }

    /// The host time of a message that arrived at `arrival` under the last JR
    /// Timestamp taken. A timestamp older than 1.048 s (half a wrap) is not used: its
    /// wrap cannot be told, as a clock's cannot. One taken before the clock
    /// restarted is dropped with the window.
    pub fn resolve_held(&self, arrival: Instant) -> JrTime {
        match self.stamp {
            Some((ticks, at)) if !silent(at, arrival) => self.resolve(ticks, arrival),
            _ => JrTime::Arrival(Unmapped::NoTimestamp),
        }
    }

    /// The host time of a message that a JR Timestamp of sender time `ticks`
    /// precedes and that arrived at `arrival`.
    pub fn resolve(&self, ticks: utility::Timestamp, arrival: Instant) -> JrTime {
        match self.lock(arrival) {
            JrLock::Waiting => return JrTime::Arrival(Unmapped::NoClock),
            JrLock::Lost => return JrTime::Arrival(Unmapped::ClockLost),
            JrLock::Locked => {}
        }
        let (Some(origin), Some(line)) = (self.origin, self.fit) else {
            return JrTime::Arrival(Unmapped::NoClock);
        };
        // The count the line gives at the arrival, and the timestamp's count nearest it.
        let elapsed = (seconds_from(origin, arrival) - line.offset) / line.slope;
        let running = line.ticks0 + elapsed.to_samples(utility::Timestamp::RATE);
        let sender = ticks.near(running);
        let host = span(line.ticks0, sender) * line.slope + line.offset;
        let sent = instant_at(origin, host).map(|at| at.min(arrival));
        match sent {
            Some(at) => JrTime::Sent {
                at,
                jitter: line.jitter,
            },
            None => JrTime::Arrival(Unmapped::OutOfRange),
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
