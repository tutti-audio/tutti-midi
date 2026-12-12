//! The File Dump writer: a [`FileDump`] as the bytes after the Non-Real Time header, the
//! inverse of the reader field for field.

use tutti_ump::U7;

use super::{FileDataPacket, FileDump, FileHeader, FileName, FileRequest, FileType};
use crate::universal::write::UniversalPayload;

impl UniversalPayload {
    /// `07 <sub-ID#2> ...`, and for a data packet its checksum.
    pub(crate) fn put_file_dump(&mut self, message: &FileDump) {
        self.put_all([0x07]);
        match message {
            FileDump::Header(header) => self.put_file_header(header),
            FileDump::Packet(packet) => self.put_file_packet(packet),
            FileDump::Request(request) => self.put_file_request(request),
        }
    }

    fn put_file_header(&mut self, header: &FileHeader) {
        self.put_all([0x01]);
        self.put_u7(U7::masked(header.source.get()));
        self.put_file_type(header.file_type);
        let length = header.length.get();
        self.put_u7s([0, 7, 14, 21].map(|shift| U7::masked((length >> shift) as u8)));
        self.put_file_name(&header.name);
    }

    fn put_file_request(&mut self, request: &FileRequest) {
        self.put_all([0x03]);
        self.put_u7(U7::masked(request.source.get()));
        self.put_file_type(request.file_type);
        self.put_file_name(&request.name);
    }

    fn put_file_type(&mut self, file_type: FileType) {
        self.put_u7s(file_type.bytes());
    }

    fn put_file_name(&mut self, name: &FileName) {
        self.put_u7s(name.as_bytes().iter().copied().map(U7::masked));
    }

    /// `02 kk cc <encoded> chksm`: the stored bytes in groups of seven, each sent as a byte of
    /// sign bits (the first byte's in bit 6) and the seven low bits of each.
    fn put_file_packet(&mut self, packet: &FileDataPacket) {
        self.put_all([0x02]);
        self.put_u7(packet.number());
        let encoded: usize = packet.data().chunks(7).map(|group| group.len() + 1).sum();
        // At most 128 encoded bytes, a data byte after the subtraction of one.
        self.put_u7(U7::masked((encoded - 1) as u8));
        for group in packet.data().chunks(7) {
            let signs = group
                .iter()
                .enumerate()
                .fold(0, |signs, (place, byte)| signs | (byte >> 7) << (6 - place));
            self.put_u7(U7::masked(signs));
            self.put_u7s(group.iter().map(|byte| U7::masked(*byte)));
        }
        self.put_checksum();
    }
}
