//! Reading and writing the Universal System Exclusive messages allocates nothing, run under
//! `assert_no_alloc`, which aborts the test on an allocation.

use assert_no_alloc::assert_no_alloc;

/// Reading and writing the Show Control (a two-phase commit message with its checksum included), Sample Dump, Notation, MTC cueing, File Dump and MTC User Bits messages allocates
/// nothing: a payload is inline and a parse builds values on the stack.
#[test]
fn universal_capability_messages_read_and_write_allocating_nothing() {
    use tutti_midi_sysex::{Addressed, Recipient, UniversalRead, read};
    use tutti_ump::sysex::Sysex7Message;

    let inputs: [&[u8]; 9] = [
        &[
            0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x01, 0x32, 0x2E, 0x31, 0x00, 0x33, 0xF7,
        ],
        &[0xF0, 0x7E, 0x7F, 0x05, 0x04, 0x01, 0x00, 0xF7],
        &[
            0xF0, 0x7F, 0x7F, 0x03, 0x02, 0x04, 0x06, 0x03, 0x24, 0x08, 0xF7,
        ],
        &[
            0xF0, 0x7E, 0x7F, 0x04, 0x07, 0x2A, 0x3B, 0x1E, 0x18, 0x63, 0x2C, 0x02, 0x01, 0x09,
            0xF7,
        ],
        &[0xF0, 0x7F, 0x7F, 0x05, 0x00, 0x04, 0x00, 0xF7],
        // An ABORT of status `80 24` for sequence 7: checksum `10 66` by MSC section 6.5.
        &[
            0xF0, 0x7F, 0x7F, 0x02, 0x01, 0x26, 0x10, 0x66, 0x09, 0x40, 0x07, 0x00, 0xF7,
        ],
        // A File Dump data packet of `81 02 FF`.
        &[
            0xF0, 0x7E, 0x7F, 0x07, 0x02, 0x00, 0x03, 0x50, 0x01, 0x02, 0x7F, 0x2B, 0xF7,
        ],
        &[
            0xF0, 0x7E, 0x7F, 0x07, 0x03, 0x02, 0x54, 0x45, 0x58, 0x54, 0x61, 0xF7,
        ],
        &[
            0xF0, 0x7F, 0x7F, 0x01, 0x02, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x03,
            0xF7,
        ],
    ];
    let messages: Vec<Sysex7Message> = inputs
        .iter()
        .map(|bytes| Sysex7Message::try_from(*bytes).unwrap())
        .collect();
    let mut written = 0;
    assert_no_alloc(|| {
        for message in &messages {
            let UniversalRead::Universal(Addressed {
                destination,
                message,
            }) = read(*message)
            else {
                panic!("read");
            };
            let payload = Addressed {
                destination,
                message,
            }
            .payload();
            written += payload.iter().count();
            assert_eq!(destination, Recipient::AllCall);
        }
    });
    assert!(written > 0);
}
