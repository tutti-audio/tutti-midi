//! The Sample Dump writer: a [`SampleDump`] as the bytes after the Non-Real Time header, the
//! inverse of the reader field for field.

use tutti_ump::{U7, U14};

use super::{
    ExtendedDumpHeader, ExtendedLoopTransmission, LoopRequest, LoopTarget, LoopTransmission,
    SampleDataPacket, SampleDump, SampleDumpHeader, SampleName, SampleText,
};
use crate::universal::write::UniversalPayload;

impl UniversalPayload {
    /// The message and, for a data packet, its checksum.
    pub(crate) fn put_sample_dump(&mut self, message: &SampleDump) {
        match message {
            SampleDump::Header(header) => self.put_dump_header(header),
            SampleDump::Packet(packet) => self.put_data_packet(packet),
            SampleDump::Request(sample) => {
                self.put_all([0x03]);
                self.put_u14_lsb_first(*sample);
            }
            SampleDump::Handshake(handshake) => {
                self.put_u7(U7::masked(handshake.kind.wire()));
                self.put_u7(handshake.packet);
            }
            SampleDump::LoopPoint(point) => self.put_loop_point(point),
            SampleDump::LoopRequest(request) => self.put_loop_request(0x02, request),
            SampleDump::Name(name) => self.put_name_transmission(name),
            SampleDump::NameRequest(sample) => {
                self.put_all([0x05, 0x04]);
                self.put_u14_lsb_first(*sample);
            }
            SampleDump::ExtendedHeader(header) => self.put_extended_header(header),
            SampleDump::ExtendedLoopPoint(point) => self.put_extended_loop_point(point),
            SampleDump::ExtendedLoopRequest(request) => self.put_loop_request(0x07, request),
        }
    }

    /// `value` as `count` data bytes, least significant first.
    fn put_le(&mut self, value: u64, count: usize) {
        for place in 0..count {
            self.put_u7(U7::masked((value >> (7 * place)) as u8));
        }
    }

    fn put_target(&mut self, target: LoopTarget) {
        let raw = match target {
            LoopTarget::Loop(number) => U14::masked(number.get()),
            LoopTarget::All => U14::MAX,
        };
        self.put_u14_lsb_first(raw);
    }

    fn put_dump_header(&mut self, header: &SampleDumpHeader) {
        self.put_all([0x01]);
        self.put_u14_lsb_first(header.sample);
        self.put_u7(U7::masked(header.format.get()));
        self.put_le(u64::from(header.period.get()), 3);
        self.put_le(u64::from(header.length.get()), 3);
        self.put_le(u64::from(header.loop_start.get()), 3);
        self.put_le(u64::from(header.loop_end.get()), 3);
        self.put_u7(U7::masked(header.loop_type.wire()));
    }

    /// `02 kk <120 bytes>` and the XOR of the bytes of the message before the checksum.
    fn put_data_packet(&mut self, packet: &SampleDataPacket) {
        self.put_all([0x02]);
        self.put_u7(packet.number);
        self.put_u7s(packet.data);
        self.put_checksum();
    }

    fn put_loop_point(&mut self, point: &LoopTransmission) {
        self.put_all([0x05, 0x01]);
        self.put_u14_lsb_first(point.sample);
        self.put_target(point.target);
        self.put_u7(U7::masked(point.loop_type.wire()));
        self.put_le(u64::from(point.start.get()), 3);
        self.put_le(u64::from(point.end.get()), 3);
    }

    fn put_loop_request(&mut self, sub: u8, request: &LoopRequest) {
        self.put_all([0x05, sub]);
        self.put_u14_lsb_first(request.sample);
        self.put_target(request.target);
    }

    fn put_text(&mut self, text: &SampleText) {
        // At most 127 bytes, a data byte.
        self.put_u7(U7::masked(text.as_slice().len() as u8));
        self.put_u7s(text.as_slice().iter().copied());
    }

    fn put_name_transmission(&mut self, name: &SampleName) {
        self.put_all([0x05, 0x03]);
        self.put_u14_lsb_first(name.sample);
        self.put_text(&name.tag);
        self.put_text(&name.name);
    }

    fn put_extended_header(&mut self, header: &ExtendedDumpHeader) {
        self.put_all([0x05, 0x05]);
        self.put_u14_lsb_first(header.sample);
        self.put_u7(U7::masked(header.format.get()));
        self.put_le(u64::from(header.rate.integer.get()), 4);
        self.put_le(u64::from(header.rate.fraction.get()), 4);
        self.put_le(header.length.get(), 5);
        self.put_le(header.loop_start.get(), 5);
        self.put_le(header.loop_end.get(), 5);
        self.put_u7(U7::masked(header.loop_type.wire()));
        self.put_u7(U7::masked(header.channels.get()));
    }

    fn put_extended_loop_point(&mut self, point: &ExtendedLoopTransmission) {
        self.put_all([0x05, 0x06]);
        self.put_u14_lsb_first(point.sample);
        self.put_target(point.target);
        self.put_u7(U7::masked(point.loop_type.wire()));
        self.put_le(point.start.get(), 5);
        self.put_le(point.end.get(), 5);
    }
}
