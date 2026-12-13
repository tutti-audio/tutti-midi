//! The discovering side of a UMP link (M2-100 Table 4, steps 2 to 4; M2-104
//! §7.1.6.1): Endpoint Discovery and the Stream negotiation that completes it.
//!
//! An [`EndpointDiscovery`] is a state machine over received messages and time. It
//! reads no clock and sends nothing itself: every step extends the caller's `out` with
//! the [`DiscoveryAction`]s it takes (a packet to send, or the result), and time comes
//! in as an [`Instant`] value from whoever drives it.
//!
//! 1. **Endpoint Discovery** (Table 4 step 2): ask for everything, and read Endpoint
//!    Info, Device Identity, Endpoint Name, Product Instance Id and the Stream
//!    Configuration Notification with an [`discovery::Reader`].
//! 2. **Select Protocol** (step 3): if the Notification does not match what is
//!    wanted, narrowed to what the Endpoint supports, send a Stream
//!    Configuration Request and wait for the Notification, which is then the
//!    truth (§7.1.6.1 step 3: the peer may refuse any part).
//! 3. **Function Blocks** (step 4): ask for every block's Info and Name. The
//!    [`discovery::Endpoint`] is built when the steps end, since its Function Block count is fixed
//!    when it is built (§7.1.2).
//!
//! A step that gets no answer within [`STEP_TIMEOUT`] is sent again, up to
//! [`DISCOVERY_ATTEMPTS`] times in all. Then Discovery and Select Protocol give up
//! and the peer is a MIDI 1.0 device ([`DiscoveryEnding::Midi1Fallback`]); Function
//! Blocks are complete with the blocks that arrived. Once every block's Info is in,
//! the Names have [`NAME_GRACE`] to follow, since a block with no name sends
//! none.

use std::time::Duration;

use web_time::Instant;

use tutti_ump::reserved::Field;
use tutti_ump::stream::Protocol;
use tutti_ump::stream::{BlockFilter, BlockSelect, DiscoveryFilter, Stream, UmpVersion};
use tutti_ump::{Message, Ump};
use tutti_ump::{discovery, function_block, stream};
use tutti_units::Losses;

use crate::deadline::Retry;
use crate::endpoint::{declared_capabilities, midi1_fallback, peer_endpoint, settle_protocol};

/// How long a step waits for its answer before it is sent again.
///
/// M2-104 and M2-100 give no timeout for the UMP Stream steps (the 3 s of
/// M2-101 §5.5.5 is MIDI-CI Discovery's). One second is ours: UMP Stream
/// replies come from the peer's firmware or driver, not a user.
pub const STEP_TIMEOUT: Duration = Duration::from_secs(1);

/// How long Function Block discovery waits for Names once every Info is in. A
/// conforming peer answers one Name per block (§7.1.9), an empty one included, so
/// the Names follow at once and the discovery ends when the last is in; the grace is for a
/// peer that sends none for a block with no name. 100 ms is ours.
pub const NAME_GRACE: Duration = Duration::from_millis(100);

/// How many times a step is sent in all, the first included. Ours: three
/// attempts, so a silent peer ends as MIDI 1.0 after
/// `3 x` [`STEP_TIMEOUT`].
pub const DISCOVERY_ATTEMPTS: u8 = 3;

/// How an Endpoint Discovery ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiscoveryEnding {
    /// The steps ran: the Endpoint's active configuration is what its last
    /// Stream Configuration Notification reported, whether or not that is what
    /// was wanted. The Function Blocks are those that were reported, and a block
    /// that was not or could not be read is an inactive placeholder.
    Negotiated,
    /// A step went unanswered: the peer is treated as a MIDI 1.0 device,
    /// whatever it had said (MIDI 1.0 Protocol, no JR Timestamps, and the one
    /// inferred Function Block).
    Midi1Fallback,
}

/// What the driver does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoveryAction {
    /// Send this packet to the peer.
    Send(Ump),
    /// The discovery is over; read [`EndpointDiscovery::endpoint`].
    Ended(DiscoveryEnding),
    /// After a [`Negotiated`](DiscoveryEnding::Negotiated) ending, the peer told
    /// something that changes what [`EndpointDiscovery::endpoint`] holds: a Stream
    /// Configuration Notification that moves the Protocol or JR Timestamps in
    /// use, or (when the Endpoint did not declare its Function Blocks static)
    /// a Function Block Info or Name that differs from what is held.
    Changed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Waiting for Endpoint Info and the Stream Configuration Notification.
    Discover,
    /// Waiting for the Notification that answers a Stream Configuration Request.
    Request(stream::Configuration),
    /// Waiting for the Info of every Function Block.
    Infos,
    /// Every Info is in, since `since`, which starts the [`NAME_GRACE`] for the Names.
    Names {
        since: Instant,
    },
    Done(DiscoveryEnding),
}

/// The discovering side of one UMP Endpoint.
///
/// Named for Endpoint Discovery (M2-104 §7.1.1), the process whose end result is a
/// described [`discovery::Endpoint`]: the Stream Configuration exchange of step 3 is part of
/// that discovery, not a process of its own that leaves anything else behind.
#[derive(Clone, Debug)]
pub struct EndpointDiscovery {
    wanted: stream::Configuration,
    phase: Phase,
    retry: Retry,
    reader: discovery::Reader,
    /// The configuration in use as the peer last said, or as [`adopt`](Self::adopt) took it.
    active: stream::Configuration,
    endpoint: Option<discovery::Endpoint>,
}

impl EndpointDiscovery {
    /// A discovery that asks for the MIDI 2.0 Protocol with JR Timestamps both
    /// ways, where the peer supports them; the Endpoint Discovery to send is in `out`.
    #[must_use]
    pub fn new(now: Instant, out: &mut impl Extend<DiscoveryAction>) -> Self {
        Self::with_wanted(
            stream::Configuration {
                protocol: Field::Value(Protocol::Midi2),
                rx_jr: true,
                tx_jr: true,
            },
            now,
            out,
        )
    }

    /// A discovery that asks for `wanted`, as the Stream Configuration Request
    /// would carry it: `rx_jr` is the peer receiving JR Timestamps, `tx_jr`
    /// the peer sending them. Each part the peer does not support is dropped
    /// from the request, and a reserved Protocol asks for MIDI 2.0. The Endpoint Discovery
    /// to send is in `out`.
    #[must_use]
    pub fn with_wanted(
        wanted: stream::Configuration,
        now: Instant,
        out: &mut impl Extend<DiscoveryAction>,
    ) -> Self {
        let connection = Self {
            wanted,
            phase: Phase::Discover,
            retry: Retry::first(now, STEP_TIMEOUT),
            reader: discovery::Reader::new(),
            active: stream::Configuration::MIDI1,
            endpoint: None,
        };
        out.extend([DiscoveryAction::Send(connection.packet_for_step())]);
        connection
    }

    /// The Endpoint the discovery learned: `None` until it [ends](Self::ending), since an
    /// Endpoint's Function Block count is fixed when it is built.
    #[must_use]
    pub const fn endpoint(&self) -> Option<&discovery::Endpoint> {
        self.endpoint.as_ref()
    }

    /// What the peer sent that the discovery refused or lost: a name that lost a packet, an
    /// Endpoint Info with a reserved Function Block count, and a Function Block Info or Name
    /// numbered outside the count the Endpoint Info declared.
    #[must_use]
    pub fn dropped(&self) -> Losses {
        self.reader.dropped()
    }

    /// How it ended, or `None` while a step is waiting.
    #[must_use]
    pub const fn ending(&self) -> Option<DiscoveryEnding> {
        match self.phase {
            Phase::Done(ending) => Some(ending),
            _ => None,
        }
    }

    /// When [`on_timeout`](Self::on_timeout) next has something to do, or
    /// `None` once ended.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Done(_) => None,
            Phase::Names { since } => Some(since + NAME_GRACE),
            _ => self.retry.deadline(),
        }
    }

    /// Takes `active` as the Protocol and JR Timestamps in use, for a
    /// configuration changed by the peer's own Stream Configuration Request
    /// that the owner granted: the peer's Notification that follows reads as
    /// no change. After a [`Midi1Fallback`](DiscoveryEnding::Midi1Fallback)
    /// ending the peer is a MIDI 1.0 device and the Endpoint stays so.
    pub fn adopt(&mut self, active: stream::Configuration) {
        self.active = active;
        if self.ending() == Some(DiscoveryEnding::Negotiated) {
            self.endpoint = peer_endpoint(&self.reader, self.active);
        }
    }

    /// Folds one message from the peer into `out`. One that is not a UMP Stream message,
    /// and one the step does not wait for, are ignored.
    ///
    /// After a [`Negotiated`](DiscoveryEnding::Negotiated) ending the peer may still
    /// change what it said, and the connection follows it, answering
    /// [`DiscoveryAction::Changed`]: a Stream Configuration Notification is the
    /// Protocol and JR Timestamps in use whenever it comes (§7.1.6.1 step 3),
    /// but a Function Block Info or Name is read only when the Endpoint did
    /// not declare its Function Blocks static (§6.1.1: a static Endpoint's
    /// blocks never change after discovery, and §7.1.8 and §7.1.9 send
    /// change Notifications only from an Endpoint that has not declared that).
    /// A Function Block outside the count Endpoint Info declared is never read,
    /// and the count never changes (§7.1.2). After a
    /// [`Midi1Fallback`](DiscoveryEnding::Midi1Fallback) ending everything is
    /// ignored: the peer is a MIDI 1.0 device.
    pub fn on_message(
        &mut self,
        message: Message,
        now: Instant,
        out: &mut impl Extend<DiscoveryAction>,
    ) {
        out.extend(self.hear(message, now));
    }

    fn hear(&mut self, message: Message, now: Instant) -> Option<DiscoveryAction> {
        let Message::Stream(stream) = message else {
            return None;
        };
        match self.phase {
            Phase::Done(DiscoveryEnding::Negotiated) => self.follow(stream),
            Phase::Done(DiscoveryEnding::Midi1Fallback) => None,
            Phase::Discover => self.discover(stream, now),
            Phase::Request(_) => match stream {
                Stream::StreamConfigurationNotification(config) => {
                    self.hear_configuration(config);
                    self.start_blocks(now)
                }
                _ => None,
            },
            Phase::Infos | Phase::Names { .. } => self.blocks(stream, now),
        }
    }

    /// Handles time having passed: when the current step has waited
    /// [`STEP_TIMEOUT`] since it was sent, sends it again, or, after
    /// [`DISCOVERY_ATTEMPTS`], gives up as the step says (see [`DiscoveryEnding`]); the action is
    /// in `out`. Calling it early is harmless.
    pub fn on_timeout(&mut self, now: Instant, out: &mut impl Extend<DiscoveryAction>) {
        out.extend(self.elapse(now));
    }

    fn elapse(&mut self, now: Instant) -> Option<DiscoveryAction> {
        if let Phase::Names { since } = self.phase {
            return if now.saturating_duration_since(since) >= NAME_GRACE {
                Some(self.end(DiscoveryEnding::Negotiated))
            } else {
                None
            };
        }
        if matches!(self.phase, Phase::Done(_)) || !self.retry.due(now) {
            return None;
        }
        if !self.retry.spent(DISCOVERY_ATTEMPTS) {
            self.retry.resend(now, STEP_TIMEOUT);
            return Some(DiscoveryAction::Send(self.packet_for_step()));
        }
        Some(match self.phase {
            Phase::Infos => self.end(DiscoveryEnding::Negotiated),
            _ => self.end(DiscoveryEnding::Midi1Fallback),
        })
    }

    /// Reads a Stream Configuration Notification: it is the configuration in use.
    fn hear_configuration(&mut self, config: stream::Configuration) {
        self.active = settle_protocol(config);
        self.reader
            .push(Stream::StreamConfigurationNotification(config));
    }

    fn discover(&mut self, stream: Stream, now: Instant) -> Option<DiscoveryAction> {
        match stream {
            Stream::EndpointInfo(_)
            | Stream::DeviceIdentity(_)
            | Stream::EndpointName(_)
            | Stream::ProductInstanceId(_) => {
                self.reader.push(stream);
            }
            Stream::StreamConfigurationNotification(config) => self.hear_configuration(config),
            _ => {}
        }
        // An Endpoint Info with a reserved count is refused by the reader, so it is never
        // heard and the step ends as a silent peer's does.
        let (Some(info), Some(_)) = (self.reader.info(), self.reader.configuration()) else {
            return None;
        };
        let wanted = self.wanted.within(declared_capabilities(info));
        if wanted == self.active {
            return self.start_blocks(now);
        }
        self.phase = Phase::Request(wanted);
        Some(self.send_step(now))
    }

    fn start_blocks(&mut self, now: Instant) -> Option<DiscoveryAction> {
        if self.declared().next().is_none() {
            return Some(self.end(DiscoveryEnding::Negotiated));
        }
        self.phase = Phase::Infos;
        Some(self.send_step(now))
    }

    fn blocks(&mut self, stream: Stream, now: Instant) -> Option<DiscoveryAction> {
        match stream {
            Stream::FunctionBlockInfo(_) | Stream::FunctionBlockName(_) => {
                self.reader.push(stream);
            }
            Stream::StreamConfigurationNotification(config) => self.hear_configuration(config),
            _ => {}
        }
        if !self
            .declared()
            .all(|id| self.reader.block_info(id).is_some())
        {
            return None;
        }
        if self.phase == Phase::Infos {
            self.phase = Phase::Names { since: now };
        }
        if self
            .declared()
            .all(|id| self.reader.block_name(id).is_some())
        {
            Some(self.end(DiscoveryEnding::Negotiated))
        } else {
            None
        }
    }

    /// A message after a negotiated ending (see [`on_message`](Self::on_message)).
    fn follow(&mut self, stream: Stream) -> Option<DiscoveryAction> {
        match stream {
            Stream::StreamConfigurationNotification(config) => {
                self.hear_configuration(config);
            }
            Stream::FunctionBlockInfo(_) | Stream::FunctionBlockName(_)
                if !self
                    .endpoint
                    .as_ref()
                    .is_some_and(discovery::Endpoint::static_blocks) =>
            {
                self.reader.push(stream);
            }
            _ => return None,
        }
        let next = peer_endpoint(&self.reader, self.active);
        if next == self.endpoint {
            return None;
        }
        self.endpoint = next;
        Some(DiscoveryAction::Changed)
    }

    /// The numbers of the Function Blocks the Endpoint Info declared.
    fn declared(&self) -> impl Iterator<Item = function_block::Id> {
        let count = self
            .reader
            .info()
            .and_then(|info| info.function_blocks.value())
            .map_or(0, |count| count.get());
        (0..count).filter_map(function_block::Id::new)
    }

    fn end(&mut self, ending: DiscoveryEnding) -> DiscoveryAction {
        self.endpoint = match ending {
            DiscoveryEnding::Negotiated => peer_endpoint(&self.reader, self.active),
            DiscoveryEnding::Midi1Fallback => Some(midi1_fallback(&self.reader)),
        };
        self.phase = Phase::Done(ending);
        DiscoveryAction::Ended(ending)
    }

    fn send_step(&mut self, now: Instant) -> DiscoveryAction {
        self.retry = Retry::first(now, STEP_TIMEOUT);
        DiscoveryAction::Send(self.packet_for_step())
    }

    fn packet_for_step(&self) -> Ump {
        let stream = match self.phase {
            Phase::Request(wanted) => Stream::StreamConfigurationRequest(wanted),
            Phase::Infos | Phase::Names { .. } => {
                Stream::FunctionBlockDiscovery(stream::BlockDiscovery {
                    block: Field::Value(BlockSelect::All),
                    filter: BlockFilter::ALL,
                })
            }
            Phase::Discover | Phase::Done(_) => {
                Stream::EndpointDiscovery(stream::EndpointDiscovery {
                    version: UmpVersion::V1_1,
                    filter: DiscoveryFilter::ALL,
                })
            }
        };
        Ump::from(Message::Stream(stream))
    }
}

#[cfg(test)]
mod tests;
