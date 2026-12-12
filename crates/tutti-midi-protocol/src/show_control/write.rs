//! The Show Control writer: a [`ShowControl`] as the bytes after the Real Time header, the
//! inverse of the reader field for field.

use tutti_ump::U7;

use super::{ShowCommand, ShowControl, ShowCue, ShowCueField};
use crate::universal::write::UniversalPayload;

impl UniversalPayload {
    /// `02 <command_format> <command> <data>`.
    pub(crate) fn put_show_control(&mut self, message: &ShowControl) {
        self.put_all([0x02]);
        self.put_u7(U7::masked(message.format.wire()));
        match &message.command {
            ShowCommand::Go(cue) => self.put_command(0x01, cue.as_ref()),
            ShowCommand::Stop(cue) => self.put_command(0x02, cue.as_ref()),
            ShowCommand::Resume(cue) => self.put_command(0x03, cue.as_ref()),
            ShowCommand::TimedGo { time, cue } => {
                self.put_all([0x04]);
                self.put_time(time.to_wire());
                self.put_optional_cue(cue.as_ref());
            }
            ShowCommand::Load(cue) => {
                self.put_all([0x05]);
                self.put_cue(cue);
            }
            ShowCommand::Set {
                control,
                value,
                time,
            } => {
                self.put_all([0x06]);
                self.put_u14_lsb_first(*control);
                self.put_u14_lsb_first(*value);
                if let Some(time) = time {
                    self.put_time(time.to_wire());
                }
            }
            ShowCommand::Fire(number) => {
                self.put_all([0x07]);
                self.put_u7(*number);
            }
            ShowCommand::AllOff => self.put_all([0x08]),
            ShowCommand::Restore => self.put_all([0x09]),
            ShowCommand::Reset => self.put_all([0x0A]),
            ShowCommand::GoOff(cue) => self.put_command(0x0B, cue.as_ref()),
            ShowCommand::GoJamClock(cue) => self.put_command(0x10, cue.as_ref()),
            ShowCommand::StandbyPlus(list) => self.put_list_command(0x11, list.as_ref()),
            ShowCommand::StandbyMinus(list) => self.put_list_command(0x12, list.as_ref()),
            ShowCommand::SequencePlus(list) => self.put_list_command(0x13, list.as_ref()),
            ShowCommand::SequenceMinus(list) => self.put_list_command(0x14, list.as_ref()),
            ShowCommand::StartClock(list) => self.put_list_command(0x15, list.as_ref()),
            ShowCommand::StopClock(list) => self.put_list_command(0x16, list.as_ref()),
            ShowCommand::ZeroClock(list) => self.put_list_command(0x17, list.as_ref()),
            ShowCommand::SetClock { time, list } => {
                self.put_all([0x18]);
                self.put_time(time.to_wire());
                self.put_optional_field(list.as_ref());
            }
            ShowCommand::MtcChaseOn(list) => self.put_list_command(0x19, list.as_ref()),
            ShowCommand::MtcChaseOff(list) => self.put_list_command(0x1A, list.as_ref()),
            ShowCommand::OpenCueList(list) => self.put_list_command(0x1B, Some(list)),
            ShowCommand::CloseCueList(list) => self.put_list_command(0x1C, Some(list)),
            ShowCommand::OpenCuePath(path) => self.put_list_command(0x1D, Some(path)),
            ShowCommand::CloseCuePath(path) => self.put_list_command(0x1E, Some(path)),
            ShowCommand::Standby {
                checksum,
                sequence,
                data,
                cue,
            } => {
                self.put_all([0x20]);
                self.put_u14_lsb_first(*checksum);
                self.put_u14_lsb_first(*sequence);
                self.put_u7s(*data);
                self.put_cue(cue);
            }
            ShowCommand::StandingBy {
                checksum,
                sequence,
                max_time,
                cue,
            } => {
                self.put_all([0x21]);
                self.put_u14_lsb_first(*checksum);
                self.put_u14_lsb_first(*sequence);
                self.put_time(max_time.to_wire());
                self.put_optional_cue(cue.as_ref());
            }
            ShowCommand::Go2pc {
                checksum,
                sequence,
                data,
                cue,
            } => {
                self.put_all([0x22]);
                self.put_u14_lsb_first(*checksum);
                self.put_u14_lsb_first(*sequence);
                self.put_u7s(*data);
                self.put_cue(cue);
            }
            ShowCommand::Complete {
                checksum,
                sequence,
                cue,
            } => {
                self.put_all([0x23]);
                self.put_u14_lsb_first(*checksum);
                self.put_u14_lsb_first(*sequence);
                self.put_optional_cue(cue.as_ref());
            }
            ShowCommand::Cancel {
                checksum,
                sequence,
                cue,
            } => {
                self.put_all([0x24]);
                self.put_u14_lsb_first(*checksum);
                self.put_u14_lsb_first(*sequence);
                self.put_cue(cue);
            }
            ShowCommand::Cancelled {
                checksum,
                status,
                sequence,
            } => {
                self.put_all([0x25]);
                self.put_u14_lsb_first(*checksum);
                self.put_u7s(status.to_bytes());
                self.put_u14_lsb_first(*sequence);
            }
            ShowCommand::Abort {
                checksum,
                status,
                sequence,
            } => {
                self.put_all([0x26]);
                self.put_u14_lsb_first(*checksum);
                self.put_u7s(status.to_bytes());
                self.put_u14_lsb_first(*sequence);
            }
        }
    }

    fn put_command(&mut self, code: u8, cue: Option<&ShowCue>) {
        self.put_all([code]);
        self.put_optional_cue(cue);
    }

    fn put_list_command(&mut self, code: u8, field: Option<&ShowCueField>) {
        self.put_all([code]);
        self.put_optional_field(field);
    }

    fn put_time(&mut self, bytes: [u8; 5]) {
        self.put_u7s(bytes.map(U7::masked));
    }

    fn put_optional_cue(&mut self, cue: Option<&ShowCue>) {
        if let Some(cue) = cue {
            self.put_cue(cue);
        }
    }

    /// `<Q_number> [00 <Q_list> [00 <Q_path>]]`.
    fn put_cue(&mut self, cue: &ShowCue) {
        self.put_ascii(cue.number());
        if let Some(list) = cue.list() {
            self.put_all([0x00]);
            self.put_ascii(list);
            if let Some(path) = cue.path() {
                self.put_all([0x00]);
                self.put_ascii(path);
            }
        }
    }

    fn put_optional_field(&mut self, field: Option<&ShowCueField>) {
        if let Some(field) = field {
            self.put_ascii(field);
        }
    }

    fn put_ascii(&mut self, field: &ShowCueField) {
        self.put_u7s(field.as_bytes().iter().copied().map(U7::masked));
    }
}
