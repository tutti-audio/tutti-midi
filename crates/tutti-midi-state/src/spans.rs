//! Where one message ends in a run of packets: the cut a sink may make.
//!
//! A System Exclusive message (7-bit or 8-bit), a Mixed Data Set chunk, and a
//! text of the UMP Stream or of Flex Data are several packets. A batch of
//! packets cut inside one of them leaves its receiver with a message that
//! never ends, so a cut falls only between messages. [`spans`] splits a
//! batch there, and is the one place that knows where a message of several
//! packets ends.
//!
//! A packet that is not a message of several is a message on its own, as is a
//! continuation or an end with no start before it. A message of several packets
//! ends when every run opened inside it has closed: SysEx8 streams, and runs on
//! different Groups, interleave (M2-104 §7.7.1), so the message holds them
//! all. A Utility packet (a JR Timestamp or Clock), a System Real Time message
//! (§7.5.2 puts them inside Flex text and a SysEx run) and a packet of a Group
//! with no run open pass through an open run and belong to the message, so a cut
//! never falls between a packet and the timestamp that precedes the next. A
//! packet of a Group that has a run open and is not part of it ends the
//! message before it.

use tutti_ump::flex::{Flex, FlexAddress, FlexTextKind};
use tutti_ump::stream::{FunctionBlockId, Stream};
use tutti_ump::sysex::Sysex8StreamId;
use tutti_ump::{Data128, Field, Form, Message, MessageType, MidiGroup, Ump};

/// Which message of several packets a packet belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Run {
    Sysex7(MidiGroup),
    Sysex8(MidiGroup, Sysex8StreamId),
    FlexText(MidiGroup, FlexAddress, FlexTextKind),
    EndpointName,
    ProductInstanceId,
    BlockName(Field<FunctionBlockId>),
}

/// A packet's place in what it is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    /// A message of one packet.
    Whole,
    /// The first packet of a message of several.
    Opens(Run),
    /// A middle packet.
    Inside(Run),
    /// The last packet.
    Closes(Run),
    /// A Mixed Data Set chunk header: this many payload packets follow.
    Chunk(usize),
}

const fn form(form: Form, run: Run) -> Part {
    match form {
        Form::Complete => Part::Whole,
        Form::Start => Part::Opens(run),
        Form::Continue => Part::Inside(run),
        Form::End => Part::Closes(run),
    }
}

fn part(ump: Ump) -> Part {
    match ump.decode() {
        Ok(Message::Sysex7(group, packet)) => form(packet.status(), Run::Sysex7(group)),
        Ok(Message::Data128(group, Data128::Sysex8(packet))) => {
            form(packet.status(), Run::Sysex8(group, packet.stream_id()))
        }
        Ok(Message::Data128(group, Data128::Sysex8Abort { stream_id })) => {
            Part::Closes(Run::Sysex8(group, stream_id))
        }
        Ok(Message::Data128(_, Data128::MixedDataHeader(header))) => {
            Part::Chunk(usize::from(header.chunk_size.payload_umps()))
        }
        Ok(Message::Flex(
            group,
            Flex::Text {
                address,
                kind,
                form: at,
                ..
            },
        )) => form(at, Run::FlexText(group, address, kind)),
        Ok(Message::Stream(Stream::EndpointName(at, _))) => form(at, Run::EndpointName),
        Ok(Message::Stream(Stream::ProductInstanceId(at, _))) => form(at, Run::ProductInstanceId),
        Ok(Message::Stream(Stream::FunctionBlockName {
            block, form: at, ..
        })) => form(at, Run::BlockName(block)),
        _ => Part::Whole,
    }
}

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

/// How many of the first packets of `items` are one message.
fn message_len<T>(
    items: &[T],
    ump: &impl Fn(&T) -> Ump,
    continuation: &impl Fn(&T) -> Continuation,
) -> usize {
    let framed = framed_len(items, ump);
    let continued = items[framed..]
        .iter()
        .take_while(|item| continuation(item) == Continuation::Continues)
        .count();
    framed + continued
}

/// How many of the first packets of `items` the wire frames as one message.
fn framed_len<T>(items: &[T], ump: &impl Fn(&T) -> Ump) -> usize {
    let Some(first) = items.first() else {
        return 0;
    };
    match part(ump(first)) {
        Part::Whole | Part::Inside(_) | Part::Closes(_) => 1,
        Part::Chunk(payloads) => {
            1 + items[1..]
                .iter()
                .take(payloads)
                .take_while(|item| {
                    matches!(
                        ump(item).decode(),
                        Ok(Message::Data128(_, Data128::MixedDataPayload { .. }))
                    )
                })
                .count()
        }
        Part::Opens(run) => {
            let mut open = OpenRuns::new();
            open.push(run);
            // The last packet known to belong to the message; a packet that
            // only passes through is held with it only if another follows.
            let mut last = 0;
            for (i, item) in items.iter().enumerate().skip(1) {
                let packet = ump(item);
                match part(packet) {
                    Part::Inside(of) if open.contains(of) => last = i,
                    Part::Closes(of) if open.contains(of) => {
                        open.remove(of);
                        last = i;
                        if open.is_empty() {
                            return i + 1;
                        }
                    }
                    Part::Opens(of) if !open.contains(of) => {
                        if !open.push(of) {
                            break;
                        }
                        last = i;
                    }
                    // What passes through an open run: Utility messages, System
                    // Real Time messages (not the rest of MT 1, which a run
                    // does not hold), UMP Stream messages (groupless), and a
                    // packet of a Group with no run open. Anything else ends
                    // the message.
                    _ if passes(packet, &open) => {}
                    _ => break,
                }
            }
            last + 1
        }
    }
}

/// Whether `packet`, which is no part of the runs `open`, sits inside them.
fn passes(packet: Ump, open: &OpenRuns) -> bool {
    match packet.message_type() {
        MessageType::Utility | MessageType::Stream => true,
        // System Real Time: status 0xF8 and above.
        MessageType::System => packet.is_system_real_time() || !open.has_group_of(packet),
        _ => !open.has_group_of(packet),
    }
}

/// The runs open inside one message: a fixed set, so the split allocates
/// nothing. SysEx8 streams, and runs of other Groups, interleave.
struct OpenRuns {
    runs: [Option<Run>; Self::MAX],
}

impl OpenRuns {
    /// More runs than this open at once end the message before the next.
    const MAX: usize = 8;

    const fn new() -> Self {
        Self {
            runs: [None; Self::MAX],
        }
    }

    /// Opens `run`; `false` when the set is full.
    fn push(&mut self, run: Run) -> bool {
        match self.runs.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => {
                *slot = Some(run);
                true
            }
            None => false,
        }
    }

    fn contains(&self, run: Run) -> bool {
        self.runs.contains(&Some(run))
    }

    fn remove(&mut self, run: Run) {
        if let Some(slot) = self.runs.iter_mut().find(|slot| **slot == Some(run)) {
            *slot = None;
        }
    }

    fn is_empty(&self) -> bool {
        self.runs.iter().all(Option::is_none)
    }

    /// Whether a run is open on the Group `packet` is on.
    fn has_group_of(&self, packet: Ump) -> bool {
        packet.group().is_some_and(|group| {
            self.runs
                .iter()
                .flatten()
                .any(|run| run.group() == Some(group))
        })
    }
}

impl Run {
    /// The Group the run is on, for the runs that have one.
    const fn group(self) -> Option<MidiGroup> {
        match self {
            Self::Sysex7(group) | Self::Sysex8(group, _) | Self::FlexText(group, ..) => Some(group),
            _ => None,
        }
    }
}

/// The messages of `items`, in order, each the nonempty slice of its packets: what a cut keeps
/// together. `ump` reads the packet an item carries, and `continuation` says whether an item goes with the
/// one before it ([`Continuation`]); `|_| Continuation::Starts` for items that never do. A message of several
/// packets whose last the batch never reaches ends where the batch does.
///
/// A message holds at most 8 runs open at once (interleaved SysEx8 streams, runs on other
/// Groups); a ninth simultaneous opener ends the message before it.
///
/// ```
/// use tutti_midi_state::{Continuation, spans};
/// use tutti_ump::{Form, Message, Ump};
/// use tutti_ump::sysex::{Sysex7Packet};
///
/// let packet = |status, data: &[u8]| {
///     Ump::from(Message::Sysex7(
///         tutti_ump::MidiGroup::MIN,
///         Sysex7Packet::new(status, data).unwrap(),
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
        let len = message_len(rest, &ump, &continuation);
        if len == 0 {
            return None;
        }
        let (message, tail) = rest.split_at(len);
        rest = tail;
        Some(message)
    })
}
