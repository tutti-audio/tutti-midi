//! The Simple Property Resources (M2-103 §8.7): `CurrentMode`, `ChannelMode`,
//! `BasicChannelRx`, `BasicChannelTx`, `LocalOn` and `ExternalSync`. Their Property
//! Data is one scalar, which `PeData` holds as its own type; this reads and writes
//! the JSON of each.

use tutti_ump::MidiChannel;

use super::super::tree::PeJson;
use super::fields::{ModeId, PeDataError, PeDataValueError, PeMidiMode, narrowed};

fn wrong(resource: &'static str, expected: &'static str) -> PeDataError {
    PeDataError::new(resource, PeDataValueError::WrongType(expected))
}

/// The JSON of CurrentMode: the id of the Mode in use (M2-106 §3).
pub(super) fn current_mode_json(mode: &ModeId) -> PeJson {
    mode.as_str().into()
}

pub(super) fn current_mode_from(json: &PeJson) -> Result<ModeId, PeDataError> {
    let text = json
        .as_str()
        .ok_or_else(|| wrong("CurrentMode", "a string"))?;
    ModeId::try_from(text)
        .map_err(|e| PeDataError::new("CurrentMode", PeDataValueError::NotValid(e.into())))
}

/// The JSON of ChannelMode: the MIDI mode of a one-channel device (M2-108 §2.2).
pub(super) fn channel_mode_json(mode: PeMidiMode) -> PeJson {
    i64::from(mode.number()).into()
}

pub(super) fn channel_mode_from(json: &PeJson) -> Result<PeMidiMode, PeDataError> {
    let PeJson::Integer(n) = json else {
        return Err(wrong("ChannelMode", "an integer"));
    };
    PeMidiMode::try_from(*n)
        .map_err(|e| PeDataError::new("ChannelMode", PeDataValueError::NotValid(e.into())))
}

/// The JSON of a Channel, written 1 to 16: BasicChannelRx (M2-108 §3) and
/// BasicChannelTx (M2-108 §4).
pub(super) fn channel_json(channel: MidiChannel) -> PeJson {
    i64::from(channel.get() + 1).into()
}

pub(super) fn channel_from(
    resource: &'static str,
    json: &PeJson,
) -> Result<MidiChannel, PeDataError> {
    let PeJson::Integer(n) = json else {
        return Err(wrong(resource, "an integer"));
    };
    narrowed::<u8, MidiChannel>(*n - 1)
        .map_err(|e| PeDataError::new(resource, PeDataValueError::NotValid(e)))
}

/// A boolean of LocalOn (M2-109 §2.2) or ExternalSync (M2-112 §2).
pub(super) fn bool_from(resource: &'static str, json: &PeJson) -> Result<bool, PeDataError> {
    match json {
        PeJson::Bool(b) => Ok(*b),
        _ => Err(wrong(resource, "a boolean")),
    }
}
