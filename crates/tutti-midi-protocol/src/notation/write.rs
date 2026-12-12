//! The Notation Information writer: a [`Notation`] as the bytes after the Real Time header,
//! the inverse of the reader field for field.

use tutti_ump::U7;

use super::{Notation, NotationTimeSignature, SignatureTiming};
use crate::universal::write::UniversalPayload;

impl UniversalPayload {
    /// `03 <sub-ID#2> ...`.
    pub(crate) fn put_notation(&mut self, message: &Notation) {
        self.put_all([0x03]);
        match message {
            Notation::BarNumber(bar) => {
                self.put_all([0x01]);
                self.put_u14_lsb_first(bar.raw());
            }
            Notation::TimeSignature(signature) => self.put_signature(signature),
        }
    }

    fn put_signature(&mut self, signature: &NotationTimeSignature) {
        self.put_all([match signature.timing {
            SignatureTiming::Immediate => 0x02,
            SignatureTiming::Delayed => 0x42,
        }]);
        // `ln`: four bytes and two a further pair, at most 126.
        let length = 4 + 2 * signature.additional().len();
        self.put_u7(U7::masked(length as u8));
        self.put_u7s([signature.meter.numerator, signature.meter.denominator]);
        self.put_u7s([
            signature.clocks_per_click,
            signature.thirty_seconds_per_quarter,
        ]);
        for pair in signature.additional() {
            self.put_u7s([pair.numerator, pair.denominator]);
        }
    }
}
