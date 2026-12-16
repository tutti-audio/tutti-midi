//! MIDI 1.0 in UMP: which packets have a MIDI 1.0 form, and the byte-stream backends' (WinMM, Web
//! MIDI) packing of bytes into UMP and back.
//!
//! A MIDI 1.0 byte stream becomes UMP Message Types 0x1, 0x2 and 0x3 on Group 1 (M2-104
//! sections 7.6, 7.3 and 7.7, "MIDI 1.0 Byte Stream Ports" in 6.2). Nothing is translated to or
//! from MIDI 2.0 (Appendix D): a packet with no MIDI 1.0 form sent to a MIDI 1.0 port is
//! refused by name.

use tutti_ump::Message;
use tutti_ump::Ump;
use tutti_ump::utility::Utility;

/// Whether `ump` has a MIDI 1.0 form: a System (0x1), MIDI 1.0 Channel Voice (0x2) or SysEx7
/// (0x3) packet, or the Utility NOOP, which has no bytes to send. The check is by message type
/// only.
pub(crate) fn has_midi1_form(ump: Ump) -> bool {
    use tutti_ump::MessageType;
    match ump.message_type() {
        MessageType::System | MessageType::Midi1ChannelVoice | MessageType::SysEx7 => true,
        MessageType::Utility => matches!(ump.decode(), Ok(Message::Utility(Utility::Noop))),
        _ => false,
    }
}

/// The position of the first packet of `packets` that has no MIDI 1.0 form.
pub(crate) fn first_without_midi1_form(packets: &[Ump]) -> Option<usize> {
    packets.iter().position(|ump| !has_midi1_form(*ump))
}

#[cfg(any(winmm_backend, web_backend, test))]
pub(crate) use bytes::{Reader, Wire, Writer};
// WinMM's driver hands over typed messages, which it packs into UMP; Web MIDI's are bytes.
#[cfg(any(winmm_backend, test))]
pub(crate) use bytes::{channel_voice_ump, system_ump};

// The byte streams of the backends that speak MIDI 1.0 bytes: WinMM and Web MIDI.
#[cfg(any(winmm_backend, web_backend, test))]
mod bytes;

#[cfg(test)]
mod tests;
