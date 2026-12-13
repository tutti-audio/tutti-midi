//! What a peer's Function Block speaks, derived from what the peer declares.
//!
//! A [`Dialect`] is the one value a sender reads to know what to send to a
//! block: the channel voice protocol the Endpoint has active (M2-104 §7.1.6.3)
//! and, for MIDI 1.0, whether the block restricts its bandwidth (§7.1.8); whether
//! JR Timestamps are in force (§7.1.6.3); and whether the MPE Profile is enabled on
//! channels of the block (M2-120 §3.1), with its zones. [`Dialect::of`] derives it from an [`Endpoint`] and
//! the [`ProfileTable`] of the block's MIDI-CI peer; it reads, it sends
//! nothing.
//!
//! The MPE Channel Response (M2-120 §3.6.3) and Optional Features (§3.7) are not
//! in a Dialect: they come from a Profile Specific Data notification and a Profile
//! Details inquiry reply, which the Endpoint and the [`ProfileTable`] do not carry
//! (a host reads the features from those).
//!
//! The MPE Profile is enabled by a Set Profile On sent to the Manager Channel
//! with a number of Channels, so a zone is a Manager Channel and a count
//! ([`MpeZoneSpan`]); the channels are those of the Group the MIDI-CI messages
//! travel on, the first Group of the block. Several zones are several enabled
//! Profiles on channels that do not overlap (M2-120 §3.4).

use tutti_ump::Protocol;

use tutti_midi_ci::ProfileTable;
use tutti_midi_profiles::{MpeTableError, MpeZoneSpan, ZoneSet, strict_mpe_zones};
use tutti_ump::stream::{Endpoint, FunctionBlockId, Midi1Port};

/// The channel voice messages a block is sent: the Protocol of the Endpoint's
/// active stream configuration (M2-104 §7.1.6.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChannelVoice {
    /// MIDI 1.0 channel voice messages, at the bandwidth the block's MIDI 1.0 field declares
    /// (M2-104 §7.1.8: [`Midi1Port::is_restricted`] is the cable rate, 31.25 kb/s).
    Midi1 {
        /// The block's MIDI 1.0 field; a block that is no MIDI 1.0 port declares no limit.
        port: Midi1Port,
    },
    /// MIDI 2.0 channel voice messages.
    Midi2,
}

/// How a block's channels are used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expression {
    /// No MPE Profile is enabled: channels are channels.
    Channelized,
    /// The MPE Profile is enabled on these zones; the channels outside them are
    /// channels.
    Mpe(ZoneSet<MpeZoneSpan>),
}

/// What to send to one Function Block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialect {
    block: FunctionBlockId,
    voice: ChannelVoice,
    jr_timestamps: bool,
    expression: Expression,
}

/// Why a block has no dialect to send in, or why what the peer declares for
/// it cannot be a dialect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DialectError {
    /// The Endpoint has no Function Block with that number.
    #[error("the Endpoint has no Function Block {}", .0.get())]
    UnknownBlock(FunctionBlockId),
    /// The block is declared inactive (M2-104 §7.1.8).
    #[error("Function Block {} is not active", .0.get())]
    Inactive(FunctionBlockId),
    /// The block only transmits.
    #[error("Function Block {} does not receive", .0.get())]
    NotReceiving(FunctionBlockId),
    /// The peer's enabled MPE Profiles are not a set of zones (M2-120 §3.1, §3.4).
    #[error(transparent)]
    Mpe(#[from] MpeTableError),
}

impl Dialect {
    /// The dialect of Function Block `block` of `endpoint`, with `table` the
    /// Profiles the block's MIDI-CI peer has reported.
    ///
    /// `endpoint` is the peer's view of itself, the Endpoint its Stream
    /// Configuration Notifications describe, so its `rx_jr` is what the peer
    /// receives: the direction this device sends.
    ///
    /// # Errors
    ///
    /// [`DialectError`] for a block the Endpoint does not have, or has inactive or
    /// transmit-only; and for an MPE Profile
    /// whose report is not a zone. One bad MPE report refuses the whole
    /// Dialect: the Profiles may not overlap (M2-120 §3.4), so a report that
    /// breaks that or the zone layout means the peer's channel state is not
    /// what the table says, and no zone of it is safe to send MPE to.
    pub fn of(
        endpoint: &Endpoint,
        block: FunctionBlockId,
        table: &ProfileTable,
    ) -> Result<Self, DialectError> {
        let declared = endpoint
            .block(block)
            .ok_or(DialectError::UnknownBlock(block))?;
        if !declared.is_active() {
            return Err(DialectError::Inactive(block));
        }
        if !declared.receives() {
            return Err(DialectError::NotReceiving(block));
        }
        let voice = match endpoint.protocol() {
            Protocol::Midi1 => ChannelVoice::Midi1 {
                port: declared.midi1(),
            },
            Protocol::Midi2 => ChannelVoice::Midi2,
        };
        Ok(Self {
            block,
            voice,
            jr_timestamps: endpoint.active().rx_jr,
            expression: expression(table)?,
        })
    }

    /// The Function Block.
    #[must_use]
    pub const fn block(&self) -> FunctionBlockId {
        self.block
    }

    /// The channel voice messages to send.
    #[must_use]
    pub const fn voice(&self) -> ChannelVoice {
        self.voice
    }

    /// Whether to prepend JR Timestamps: the Endpoint receives them (M2-104 §7.1.6.3).
    #[must_use]
    pub const fn jr_timestamps(&self) -> bool {
        self.jr_timestamps
    }

    /// How the channels are used.
    #[must_use]
    pub const fn expression(&self) -> &Expression {
        &self.expression
    }
}

/// The zones of the MPE Profiles `table` has enabled, strictly: a Profile that
/// makes no zone is an error. A caller that must know the peer is
/// understood (building a [`Dialect`]) wants this reading; a caller that
/// follows what a peer enabled and skips the rest wants
/// [`mpe_zones`](tutti_midi_profiles::mpe_zones).
fn expression(table: &ProfileTable) -> Result<Expression, DialectError> {
    Ok(strict_mpe_zones(table)?.map_or(Expression::Channelized, Expression::Mpe))
}

#[cfg(test)]
mod tests;
