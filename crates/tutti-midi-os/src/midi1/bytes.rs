//! The byte-stream backends' packing of MIDI 1.0 bytes into UMP and back: [`Reader`] and
//! [`Writer`], and the packets of one message.
//!
//! A byte stream has no Group, so its packets are on the first (M2-104 section 6.2, "MIDI 1.0 Byte
//! Stream Ports"). Nothing here allocates once a [`Writer`] is made: a [`Reader`] holds its scratch
//! inline.

use arrayvec::ArrayVec;
use tutti_ump::assembler::{CapacityError, Step};
use tutti_ump::midi1::{MidiChannel, channel_voice, system};
use tutti_ump::{Group, Message, Ump, byte_stream, sysex7};

/// The Group of a byte stream: it has none, so its UMPs are on the first.
const GROUP: Group = Group::MIN;

/// The UMP of a MIDI 1.0 Channel Voice message (type 2), on Group 1.
#[cfg(any(winmm_backend, test))]
pub(crate) fn channel_voice_ump(channel: MidiChannel, message: channel_voice::Message) -> Ump {
    Ump::from(Message::Midi1ChannelVoice(
        tutti_ump::Address {
            group: GROUP,
            channel,
        },
        message,
    ))
}

/// The UMP of a System message (type 1), on Group 1.
#[cfg(any(winmm_backend, test))]
pub(crate) fn system_ump(message: system::Message) -> Ump {
    Ump::from(Message::System(GROUP, message))
}

/// A MIDI 1.0 byte stream into UMP, one byte at a time. A byte yields at most two messages,
/// held in an array of the reader, not a `Vec`.
#[derive(Clone, Debug)]
pub(crate) struct Reader {
    reader: byte_stream::Reader,
    scratch: ArrayVec<Message, 2>,
}

impl Reader {
    pub(crate) const fn new() -> Self {
        Self {
            reader: byte_stream::Reader::new(GROUP),
            scratch: ArrayVec::new_const(),
        }
    }

    /// Reads `bytes` in order and calls `out` for each UMP they complete. A SysEx message
    /// that spans calls continues in the reader; its first packet carries the `0xF0`.
    pub(crate) fn push(&mut self, bytes: &[u8], mut out: impl FnMut(Ump)) {
        for &byte in bytes {
            self.reader.push(byte, &mut self.scratch);
            for message in self.scratch.drain(..) {
                out(Ump::from(message));
            }
        }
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

/// What a UMP is on a MIDI 1.0 wire.
#[derive(Debug)]
pub(crate) enum Wire<'a> {
    /// A MIDI 1.0 Channel Voice message and its channel.
    Voice(MidiChannel, channel_voice::Message),
    /// A System Common or System Real Time message.
    System(system::Message),
    /// A System Exclusive message joined from its SysEx7 packets: the payload between `F0`
    /// and `F7`.
    SysEx(sysex7::Payload<'a>),
    /// Nothing to send: a Utility NOOP, or a packet of a SysEx message that is not yet
    /// whole, or that was dropped.
    Nothing,
}

/// UMP into what a MIDI 1.0 wire carries, joining SysEx7 packets into one message of at most
/// `sysex_capacity` bytes.
#[derive(Debug)]
pub(crate) struct Writer {
    assembler: sysex7::Assembler<Box<[u8]>>,
}

impl Writer {
    /// A writer that joins messages of up to `sysex_capacity` payload bytes. The buffer is
    /// allocated here.
    ///
    /// # Errors
    ///
    /// [`CapacityError`] if the assembler cannot be made (not for one lane).
    pub(crate) fn new(sysex_capacity: usize) -> Result<Self, CapacityError> {
        Ok(Self {
            assembler: sysex7::Assembler::boxed(sysex_capacity, 1)?,
        })
    }

    /// What `ump` is on the wire. The caller has checked that it has a MIDI 1.0 form; a
    /// packet that has none is [`Wire::Nothing`].
    pub(crate) fn push(&mut self, ump: Ump) -> Wire<'_> {
        match self.assembler.push(ump) {
            Step::Complete(payload) => return Wire::SysEx(payload),
            Step::Consumed => return Wire::Nothing,
            Step::Ignored => {}
        }
        match ump.decode() {
            Ok(Message::Midi1ChannelVoice(address, message)) => {
                Wire::Voice(address.channel, message)
            }
            Ok(Message::System(_, message)) => Wire::System(message),
            _ => Wire::Nothing,
        }
    }

    /// The messages lost for being longer than the capacity, or broken.
    pub(crate) fn dropped(&self) -> tutti_ump::tutti_units::Losses {
        self.assembler.dropped()
    }
}
