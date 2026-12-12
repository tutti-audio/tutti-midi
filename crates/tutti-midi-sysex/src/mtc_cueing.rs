//! MTC Cueing (the MIDI Time Code specification, MIDI Cueing; M1 Table VIIa): the Set-Up
//! messages that address one unit of a system, Universal Non-Real Time System Exclusive
//! sub-ID#1 `04` ([`MtcSetUp`], with the time of the event), and their Real Time counterparts,
//! sub-ID#1 `05` ([`MtcCueing`], without a time: "as soon as you receive this").
//!
//! [`read()`](fn@crate::read) turns each into [`Universal::MtcSetUp`](crate::Universal::MtcSetUp)
//! or [`Universal::MtcCueing`](crate::Universal::MtcCueing), and
//! [`Addressed::payload`](crate::Addressed::payload) writes the bytes back.
//!
//! # The event
//!
//! A message is an event type (sub-ID#2, `00` to `0E`), an event number (`sl sm`, 14 bits LSB
//! first: for a punch the track, otherwise the event or cue) and for some types additional
//! information. The Real Time form has no Delete types and one Special, System Stop (`04 00`,
//! "all others reserved"): the reserved sub-IDs and special codes are
//! [`UniversalRead::Unrecognized`](crate::UniversalRead::Unrecognized).
//!
//! The time of a Set-Up is `hr mn sc fr ff` (`hr` is `0yyzzzzz`, the frame rate code over the
//! hours) over the existing [`MtcTimeCode`]; `ff` is the fractional frame in hundredths, `00`
//! to `99`. The Special set-ups `01 00` to `04 00` "ignore the event time field": it is read
//! and kept like any other, and must still be a time code.
//!
//! # Additional information
//!
//! Additional information is "a nibblized MIDI data stream, LS nibble first" (an event name:
//! nibblized ASCII): one byte `0000nnnn` a nibble. [`CueInfo`] holds the nibbles, at most
//! [`MTC_MAX_INFO_NIBBLES`], a bound this crate sets (the text states none).

mod read;
mod write;

use tutti_midi_derive::WireEnum;
use tutti_ump::{U4, U14};

use crate::inline_list::InlineList;
use crate::machine_control::MmcSubframes;
use crate::universal::MtcTimeCode;

pub(crate) use read::{parse_cueing, parse_set_up, reads_cueing, reads_set_up};

/// The most nibbles of additional information the crate holds: 128, sixty-four bytes. The MTC
/// text sets no maximum; a message with more is
/// [`UniversalRead::Malformed`](crate::UniversalRead::Malformed).
pub const MTC_MAX_INFO_NIBBLES: usize = 128;

/// The additional information of an event: a nibblized stream, least significant nibble
/// first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CueInfo(InlineList<U4, MTC_MAX_INFO_NIBBLES>);

impl CueInfo {
    /// No information.
    #[must_use]
    pub fn empty() -> Self {
        Self(InlineList::new())
    }

    /// The information of these nibbles; `None` for more than [`MTC_MAX_INFO_NIBBLES`].
    #[must_use]
    pub fn from_nibbles(nibbles: &[U4]) -> Option<Self> {
        InlineList::from_slice(nibbles).map(Self)
    }

    /// The information that carries `data`, each byte as its low nibble and then its high one
    /// (the MIDI Note On `91 46 7F` is `01 09 06 04 0F 07`); `None` for more than
    /// [`MTC_MAX_INFO_NIBBLES`] / 2 bytes.
    #[must_use]
    pub fn from_data(data: &[u8]) -> Option<Self> {
        let mut list = InlineList::new();
        for byte in data {
            list.push(U4::masked(*byte)).then_some(())?;
            list.push(U4::masked(*byte >> 4)).then_some(())?;
        }
        Some(Self(list))
    }

    /// The nibbles.
    #[must_use]
    pub fn nibbles(&self) -> &[U4] {
        self.0.as_slice()
    }

    /// The bytes the nibbles make, low nibble first; a last odd nibble has no byte.
    pub fn data(&self) -> impl Iterator<Item = u8> + '_ {
        self.nibbles()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[low, high]| low.get() | (high.get() << 4))
    }

    /// The nibbles pushed one by one: whether there was room.
    pub(crate) fn push(&mut self, nibble: U4) -> bool {
        self.0.push(nibble)
    }
}

/// The Set-Up types `00 sl` of the Special event (the event number `sl 00`), which affect a
/// unit globally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, WireEnum)]
pub enum MtcSpecial {
    /// `00 00`: Time Code Offset, the unit's relative offset from the master time code.
    #[wire(0x00)]
    TimeCodeOffset,
    /// `01 00`: Enable Event List, to execute its events at their time.
    #[wire(0x01)]
    EnableEventList,
    /// `02 00`: Disable Event List, not to execute them, without erasing them.
    #[wire(0x02)]
    DisableEventList,
    /// `03 00`: Clear Event List, to erase its entire event list.
    #[wire(0x03)]
    ClearEventList,
    /// `04 00`: System Stop, the time when the unit may shut down.
    #[wire(0x04)]
    SystemStop,
    /// `05 00`: Event List Request, to send its event list from the time of the message on.
    #[wire(0x05)]
    EventListRequest,
}

/// The time of a Set-Up message: `hr mn sc fr ff`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MtcCueTime {
    /// The labels and the frame rate.
    pub time_code: MtcTimeCode,
    /// The fractional frame, `ff`, in hundredths of a frame.
    pub subframes: MmcSubframes,
}

/// An event a Set-Up or a Real Time cueing message states: its type, its number and its
/// additional information. A number is 14 bits, `sl` the low seven.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MtcEvent {
    /// `01` Punch In: enables record mode; the number is the track to record.
    PunchIn(U14),
    /// `02` Punch Out: disables record mode.
    PunchOut(U14),
    /// `05` Event Start: starts the running or playback of an event.
    EventStart(U14),
    /// `06` Event Stop.
    EventStop(U14),
    /// `07` Event Start with additional information.
    EventStartWithInfo(U14, CueInfo),
    /// `08` Event Stop with additional information.
    EventStopWithInfo(U14, CueInfo),
    /// `0B` Cue Point: an individual event occurrence, a "hit" point.
    CuePoint(U14),
    /// `0C` Cue Point with additional information.
    CuePointWithInfo(U14, CueInfo),
    /// `0E` Event Name in additional information: nibblized ASCII naming the event number.
    EventName(U14, CueInfo),
}

/// What a Non-Real Time Set-Up message asks (sub-ID#2 `00` to `0E`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MtcSetUpAction {
    /// `00` Special: the event number is `sl 00`, the [`MtcSpecial`] code.
    Special(MtcSpecial),
    /// An event of either form.
    Event(MtcEvent),
    /// `03` Delete Punch In: deletes the point matching the time and the track.
    DeletePunchIn(U14),
    /// `04` Delete Punch Out.
    DeletePunchOut(U14),
    /// `09` Delete Event Start: deletes the matching event, with or without information.
    DeleteEventStart(U14),
    /// `0A` Delete Event Stop.
    DeleteEventStop(U14),
    /// `0D` Delete Cue Point.
    DeleteCuePoint(U14),
}

/// A Non-Real Time MTC Cueing Set-Up message (`04`): an action at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MtcSetUp {
    /// The SMPTE/MIDI Time Code time at which the event is to occur.
    pub time: MtcCueTime,
    /// What it asks.
    pub action: MtcSetUpAction,
}

/// A Real Time MTC Cueing message (`05`): an event "as soon as you receive this".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MtcCueing {
    /// `00` Special, `04 00`: System Stop.
    SystemStop,
    /// An event.
    Event(MtcEvent),
}
