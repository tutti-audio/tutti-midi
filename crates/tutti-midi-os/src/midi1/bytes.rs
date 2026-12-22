//! [`Reader`]: `tutti-ump`'s byte-stream reader, giving each message as a UMP.
//!
//! A byte stream has no Group, so this crate puts its packets on the first; M2-104 section 6.2,
//! "MIDI 1.0 Byte Stream Ports", says only that the Function Blocks of such a port span a single
//! Group. Nothing here allocates.

use tutti_ump::{Group, Message, Ump, byte_stream};

/// The Group of a byte stream: it has none, so its UMPs are on the first.
pub(crate) const GROUP: Group = Group::MIN;

/// A MIDI 1.0 byte stream into UMP.
#[derive(Clone, Debug)]
pub(crate) struct Reader {
    reader: byte_stream::Reader,
}

/// Hands each message it is extended with to a function, as a UMP.
struct Emit<F>(F);

impl<F: FnMut(Ump)> Extend<Message> for Emit<F> {
    fn extend<I: IntoIterator<Item = Message>>(&mut self, messages: I) {
        for message in messages {
            (self.0)(Ump::from(message));
        }
    }
}

impl Reader {
    pub(crate) const fn new() -> Self {
        Self {
            reader: byte_stream::Reader::new(GROUP),
        }
    }

    /// Reads `bytes` in order and calls `out` for each UMP they complete. A SysEx message
    /// that spans calls continues in the reader; its first packet carries the `0xF0`.
    pub(crate) fn push(&mut self, bytes: &[u8], out: impl FnMut(Ump)) {
        self.reader.push_all(bytes, &mut Emit(out));
    }

    /// Reads one whole message that arrives by itself (a Web MIDI event holds one message): the
    /// channel message in progress ends with it, and running status is forgotten.
    #[cfg_attr(
        not(any(web_backend, test)),
        expect(dead_code, reason = "Web MIDI's, which delivers one message at a time")
    )]
    pub(crate) fn end_of_message(&mut self) {
        self.reader.end_of_message();
    }

    /// Forgets what is being read: a message in progress, a System Exclusive message among
    /// them, and running status. The driver's notice of a broken System Exclusive message ends
    /// the one it had.
    #[cfg(any(winmm_backend, test))]
    pub(crate) fn reset(&mut self) {
        self.reader.reset();
    }
}
