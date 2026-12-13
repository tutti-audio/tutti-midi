//! Where one message ends in a batch of packets: the cut a sink may make.
//!
//! The wire's framing of a message of several packets is `tutti_ump::assembler::message_len`'s (M2-104
//! §7.7.1 and the assemblers'). This module adds the one fact that is policy: a sender may mark
//! the packets of one event it made of several, so that a cut does not fall between them.

use tutti_ump::Ump;

use tutti_ump::assembler::message_len;

/// Whether a packet is a message of its own or goes with the packet before it.
///
/// A sender that makes several packets of one event (a MIDI 2.0 registered
/// controller translated to the Control Changes that select it and set its value)
/// marks all after the first, so that a cut does not fall between them: a
/// receiver left with the controller selected and no value is wrong until the
/// next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Continuation {
    /// The packet begins its own message, or is one the wire frames itself.
    #[default]
    Starts,
    /// The packet belongs to the message of the packet before it.
    Continues,
}

/// How many of the first packets of `items` are one message: the wire's framing and the
/// packets marked as continuing it.
fn len_with_continuation<T>(
    items: &[T],
    ump: &impl Fn(&T) -> Ump,
    continuation: &impl Fn(&T) -> Continuation,
) -> usize {
    let framed = message_len(items, ump);
    let continued = items[framed..]
        .iter()
        .take_while(|item| continuation(item) == Continuation::Continues)
        .count();
    framed + continued
}

/// The messages of `items`, in order, each the nonempty slice of its packets: what a cut keeps
/// together. `ump` reads the packet an item carries, and `continuation` says whether an item goes with the
/// one before it ([`Continuation`]); `|_| Continuation::Starts` for items that never do. A message of several
/// packets whose last the batch never reaches ends where the batch does.
///
/// The framing is `tutti_ump::assembler::message_len`'s.
///
/// ```
/// use tutti_midi_state::{Continuation, spans};
/// use tutti_ump::sysex7::Form;
/// use tutti_ump::{Message, Ump};
/// use tutti_ump::sysex7::Packet;
///
/// let packet = |status, data: &[u8]| {
///     Ump::from(Message::SysEx7(
///         tutti_ump::MidiGroup::MIN,
///         Packet::new(status, data).unwrap(),
///     ))
/// };
/// let batch = [
///     packet(Form::Start, &[1, 2, 3, 4, 5, 6]),
///     packet(Form::End, &[7]),
///     packet(Form::Complete, &[8]),
/// ];
/// let lens: Vec<_> = spans(&batch, |ump| *ump, |_| Continuation::Starts)
///     .map(<[Ump]>::len)
///     .collect();
/// assert_eq!(lens, [2, 1]);
/// ```
pub fn spans<T>(
    items: &[T],
    ump: impl Fn(&T) -> Ump + Clone,
    continuation: impl Fn(&T) -> Continuation + Clone,
) -> impl Iterator<Item = &[T]> + Clone {
    let mut rest = items;
    core::iter::from_fn(move || {
        let len = len_with_continuation(rest, &ump, &continuation);
        if len == 0 {
            return None;
        }
        let (message, tail) = rest.split_at(len);
        rest = tail;
        Some(message)
    })
}
