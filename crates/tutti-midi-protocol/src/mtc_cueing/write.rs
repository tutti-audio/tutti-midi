//! The MTC Cueing writer: an [`MtcSetUp`] or an [`MtcCueing`] as the bytes after the Universal
//! header, the inverse of the reader field for field.

use tutti_ump::U7;

use super::{CueInfo, MtcCueTime, MtcCueing, MtcEvent, MtcSetUp, MtcSetUpAction, MtcSpecial};
use crate::universal::write::UniversalPayload;

/// The set-up type (sub-ID#2) of an event.
const fn event_type(event: &MtcEvent) -> u8 {
    match event {
        MtcEvent::PunchIn(_) => 0x01,
        MtcEvent::PunchOut(_) => 0x02,
        MtcEvent::EventStart(_) => 0x05,
        MtcEvent::EventStop(_) => 0x06,
        MtcEvent::EventStartWithInfo(..) => 0x07,
        MtcEvent::EventStopWithInfo(..) => 0x08,
        MtcEvent::CuePoint(_) => 0x0B,
        MtcEvent::CuePointWithInfo(..) => 0x0C,
        MtcEvent::EventName(..) => 0x0E,
    }
}

impl UniversalPayload {
    /// `04 st hr mn sc fr ff sl sm info?`.
    pub(crate) fn put_mtc_set_up(&mut self, message: &MtcSetUp) {
        self.put_all([0x04]);
        match &message.action {
            MtcSetUpAction::Special(special) => {
                self.put_all([0x00]);
                self.put_cue_time(&message.time);
                self.put_special(*special);
            }
            MtcSetUpAction::Event(event) => {
                self.put_all([event_type(event)]);
                self.put_cue_time(&message.time);
                self.put_event_data(event);
            }
            MtcSetUpAction::DeletePunchIn(number) => self.put_delete(0x03, &message.time, *number),
            MtcSetUpAction::DeletePunchOut(number) => self.put_delete(0x04, &message.time, *number),
            MtcSetUpAction::DeleteEventStart(number) => {
                self.put_delete(0x09, &message.time, *number);
            }
            MtcSetUpAction::DeleteEventStop(number) => {
                self.put_delete(0x0A, &message.time, *number);
            }
            MtcSetUpAction::DeleteCuePoint(number) => self.put_delete(0x0D, &message.time, *number),
        }
    }

    /// `05 st sl sm info?`.
    pub(crate) fn put_mtc_cueing(&mut self, message: &MtcCueing) {
        self.put_all([0x05]);
        match message {
            MtcCueing::SystemStop => {
                self.put_all([0x00]);
                self.put_special(MtcSpecial::SystemStop);
            }
            MtcCueing::Event(event) => {
                self.put_all([event_type(event)]);
                self.put_event_data(event);
            }
        }
    }

    fn put_cue_time(&mut self, time: &MtcCueTime) {
        let timecode = time.time_code.timecode();
        self.put_u7s(
            [
                time.time_code.hours_byte(),
                timecode.minutes(),
                timecode.seconds(),
                timecode.frames(),
                time.subframes.get(),
            ]
            .map(U7::masked),
        );
    }

    fn put_delete(&mut self, st: u8, time: &MtcCueTime, number: tutti_ump::U14) {
        self.put_all([st]);
        self.put_cue_time(time);
        self.put_u14_lsb_first(number);
    }

    /// `sl sm` of a Special: the code and zero.
    fn put_special(&mut self, special: MtcSpecial) {
        self.put_u7s([U7::masked(special.wire()), U7::MIN]);
    }

    /// The event number and, for the types that have it, the additional information.
    fn put_event_data(&mut self, event: &MtcEvent) {
        let (number, info): (_, Option<&CueInfo>) = match event {
            MtcEvent::PunchIn(number)
            | MtcEvent::PunchOut(number)
            | MtcEvent::EventStart(number)
            | MtcEvent::EventStop(number)
            | MtcEvent::CuePoint(number) => (*number, None),
            MtcEvent::EventStartWithInfo(number, info)
            | MtcEvent::EventStopWithInfo(number, info)
            | MtcEvent::CuePointWithInfo(number, info)
            | MtcEvent::EventName(number, info) => (*number, Some(info)),
        };
        self.put_u14_lsb_first(number);
        if let Some(info) = info {
            self.put_u7s(info.nibbles().iter().map(|nibble| U7::masked(nibble.get())));
        }
    }
}
