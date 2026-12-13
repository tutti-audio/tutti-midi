//! The Stream IDs of a System Exclusive 8 receiver (M2-104 section 7.8) and which of them a
//! sender has in use.

use core::cell::Cell;
use core::iter::FusedIterator;

use tutti_midi_set::MidiSet;
use tutti_ump::sysex as ump;
use tutti_ump::sysex::{Sysex8StreamCount, Sysex8StreamId};
use tutti_ump::{Data128, Message, MidiGroup, Ump};

/// The Stream IDs of a SysEx 8 receiver (section 7.8, "Stream id") and which
/// of them are in use: the only source of a [`Sysex8Stream`], so the only
/// source of a Stream ID on the wire.
///
/// A receiver that declares `N` simultaneous streams (the `Max Number of
/// SysEx 8 Streams` of its Function Block Info, `2..=255`) takes the Stream
/// IDs `0` to `N - 1`. `1` is one stream, ID 0, and `0` is a receiver that
/// takes no System Exclusive 8 at all: [`open`](Self::open) never succeeds.
/// A sender that cannot discover the receiver ([`default`](Self::default))
/// sends one stream at a time, ID 0. [`open`](Self::open) hands out the lowest
/// free ID and answers `None` while all are in use, so two messages never
/// share an ID. A merger opens one stream per source it is writing, all from
/// the one `Sysex8StreamIds` of its receiver.
///
/// An ID is in use from [`open`](Self::open) until its [`Sysex8Stream`] is
/// dropped unused, or the [`Sysex8Packets`] of its message is dropped
/// finished, [aborted](Sysex8Packets::abort) or
/// [ended early](Sysex8Packets::end_early). A message dropped part-way owes
/// an abort: its ID stays in use until [`take_abort`](Self::take_abort).
///
/// The count is the Function Block's, shared by all its Groups: with the
/// receiver keying messages by Group and ID, that only uses fewer IDs than
/// allowed. The allocator is single-threaded (`Cell`, so not `Sync`); a
/// merger over several threads needs its own lock.
///
/// ```
/// use tutti_midi_state::Sysex8StreamIds;
/// use tutti_ump::{Data128, Message};
/// use tutti_ump::sysex::Sysex8StreamCount;
///
/// let ids = Sysex8StreamIds::new(Sysex8StreamCount::new(2));
/// let first = ids.open().unwrap();
/// let second = ids.open().unwrap();
/// assert!(ids.open().is_none());
/// let wire = |s: tutti_midi_state::Sysex8Stream<'_>| {
///     let ump = s.packets(tutti_ump::MidiGroup::new(0).unwrap(), &[1]).next().unwrap();
///     let Ok(Message::Data128(_, Data128::Sysex8(p))) = ump.decode() else { unreachable!() };
///     p.stream_id()
/// };
/// assert_eq!((wire(first).get(), wire(second).get()), (0, 1));
/// // Both messages are written: both IDs are free again.
/// assert!(ids.open().is_some());
/// ```
///
/// It is neither `Clone` nor `Copy`: a copy would duplicate which IDs are in
/// use and hand the same one out twice.
///
/// ```compile_fail,E0599
/// use tutti_midi_state::Sysex8StreamIds;
///
/// let ids = Sysex8StreamIds::default();
/// let copy = ids.clone();
/// ```
#[derive(Debug)]
pub struct Sysex8StreamIds {
    /// The streams the receiver takes.
    count: Sysex8StreamCount,
    /// The Stream IDs in use.
    used: Cell<MidiSet<Sysex8StreamId>>,
    /// The Group of the unfinished message of each Stream ID that is owed an
    /// abort; the ID stays in use until [`take_abort`](Self::take_abort).
    owed: Cell<[Option<MidiGroup>; STREAM_COUNT_MAX]>,
}

/// The most streams a receiver declares: a Function Block's SysEx 8 stream count is a byte
/// ([`Sysex8StreamCount`]), and its Stream IDs are the numbers below it.
const STREAM_COUNT_MAX: usize = u8::MAX as usize;

impl Default for Sysex8StreamIds {
    /// The Stream IDs of a receiver whose Function Block Info has not been
    /// discovered: one stream, ID 0.
    fn default() -> Self {
        Self::new(Sysex8StreamCount::new(1))
    }
}

impl Sysex8StreamIds {
    /// The Stream IDs of a receiver that declared `max_streams` simultaneous
    /// SysEx 8 streams in its Function Block Info: `0` takes none, `1` takes
    /// one, `N` takes `N`.
    #[must_use]
    pub const fn new(max_streams: Sysex8StreamCount) -> Self {
        Self {
            count: max_streams,
            used: Cell::new(MidiSet::EMPTY),
            owed: Cell::new([None; STREAM_COUNT_MAX]),
        }
    }

    /// How many streams the receiver takes; the Stream IDs are `0` to one
    /// less.
    #[must_use]
    pub const fn count(&self) -> Sysex8StreamCount {
        self.count
    }

    /// Take the lowest free Stream ID, or `None` while all are in use (or the
    /// receiver takes none).
    pub fn open(&self) -> Option<Sysex8Stream<'_>> {
        let used = self.used.get();
        let id = (0..self.count.get())
            .map(Sysex8StreamId::new)
            .find(|&id| !used.contains(id))?;
        self.set(id, true);
        Some(Sysex8Stream {
            ids: self,
            id,
            keep: false,
        })
    }

    /// The abort (section 7.8.1: an End with `# of bytes` `0xF`) of the lowest
    /// Stream ID whose message was dropped part-way, on that message's Group,
    /// or `None` when none is owed. Taking it frees the ID: the caller writes
    /// what it returns. A sender drains this before [`open`](Self::open), or
    /// in a loop, because [`open`](Self::open) never hands out an ID that is
    /// owed an abort.
    #[must_use = "the abort is written to the receiver; the Stream ID is free once it is taken"]
    pub fn take_abort(&self) -> Option<Ump> {
        let mut owed = self.owed.get();
        let id = (0..self.count.get())
            .find(|&i| owed[usize::from(i)].is_some())
            .map(Sysex8StreamId::new)?;
        let group = owed[usize::from(id.get())].take()?;
        self.owed.set(owed);
        self.set(id, false);
        Some(Ump::from(Message::Data128(
            group,
            Data128::Sysex8Abort { stream_id: id },
        )))
    }

    fn set(&self, id: Sysex8StreamId, on: bool) {
        let mut used = self.used.get();
        if on {
            used.insert(id);
        } else {
            used.remove(id);
        }
        self.used.set(used);
    }
}

/// One Stream ID taken from a [`Sysex8StreamIds`]: the proof that the ID is
/// one the receiver takes and that no other message is using it. It borrows
/// its allocator, and [`packets`](Self::packets) consumes it.
///
/// ```compile_fail,E0382
/// use tutti_ump::{MidiGroup};
/// use tutti_midi_state::Sysex8StreamIds;
///
/// let ids = Sysex8StreamIds::default();
/// let stream = ids.open().unwrap();
/// let _first = stream.packets(MidiGroup::new(0).unwrap(), &[1]);
/// let _second = stream.packets(MidiGroup::new(0).unwrap(), &[2]);
/// ```
///
/// ```compile_fail,E0599
/// use tutti_midi_state::Sysex8StreamIds;
///
/// let ids = Sysex8StreamIds::default();
/// let stream = ids.open().unwrap();
/// let _copy = stream.clone();
/// ```
///
/// ```compile_fail,E0597
/// use tutti_midi_state::Sysex8StreamIds;
///
/// let stream = {
///     let ids = Sysex8StreamIds::default();
///     ids.open().unwrap()
/// };
/// drop(stream);
/// ```
#[derive(Debug)]
pub struct Sysex8Stream<'a> {
    ids: &'a Sysex8StreamIds,
    id: Sysex8StreamId,
    /// Set by an unfinished message: the ID is owed an abort, not free.
    keep: bool,
}

impl Drop for Sysex8Stream<'_> {
    /// An ID dropped unused, or whose message was written, is free again.
    fn drop(&mut self) {
        if !self.keep {
            self.ids.set(self.id, false);
        }
    }
}

impl<'a> Sysex8Stream<'a> {
    /// `payload` (the bytes after the Stream ID) as the packets of one
    /// message of this stream on `group`: see [`Sysex8Packets`].
    pub fn packets(self, group: MidiGroup, payload: &'a [u8]) -> Sysex8Packets<'a> {
        let packets = ump::Sysex8Packets::new(group, self.id, payload);
        Sysex8Packets {
            stream: self,
            group,
            packets,
            started: false,
            ended: false,
        }
    }
}

/// The packets of one SysEx 8 message (section 7.8), from
/// [`Sysex8Stream::packets`].
///
/// A payload of up to 13 bytes is one `Complete` packet (an empty one is a
/// `Complete` that holds the Stream ID alone, `# of bytes` 1). A longer one is
/// a `Start`, any number of `Continue`, then an `End`, each carrying 13 bytes
/// but the last, which carries one to 13. The packets carry no timing and
/// nothing is allocated. [`Sysex8Assembler`](tutti_ump::sysex::Sysex8Assembler) is the inverse.
///
/// The Stream ID is in use until the iterator is dropped having written every
/// packet, or [`abort`](Self::abort) or [`end_early`](Self::end_early) ends
/// the message. Dropped part-way, the message is open on the receiver: its ID
/// stays in use and is owed an abort, which
/// [`Sysex8StreamIds::take_abort`] gives (section 7.8.1).
///
/// ```
/// use tutti_midi_state::Sysex8StreamIds;
/// use tutti_ump::{Data128, Message, MidiGroup, Form};
///
/// let ids = Sysex8StreamIds::default();
/// let mut packets = ids.open().unwrap().packets(MidiGroup::MIN, &[0xFF; 14]);
/// assert_eq!(packets.len(), 2);
/// let Ok(Message::Data128(_, Data128::Sysex8(first))) = packets.next().unwrap().decode() else {
///     unreachable!()
/// };
/// assert_eq!(first.status(), Form::Start);
/// ```
#[derive(Debug)]
#[must_use = "packets are written by iterating; an unfinished message keeps its Stream ID"]
pub struct Sysex8Packets<'a> {
    stream: Sysex8Stream<'a>,
    group: MidiGroup,
    packets: ump::Sysex8Packets<'a>,
    /// Whether a packet has been yielded.
    started: bool,
    /// Whether the message was ended by [`abort`](Self::abort) or [`end_early`](Self::end_early).
    ended: bool,
}

impl Iterator for Sysex8Packets<'_> {
    type Item = Ump;

    fn next(&mut self) -> Option<Ump> {
        let packet = self.packets.next()?;
        self.started = true;
        Some(packet)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.packets.size_hint()
    }
}

impl Sysex8Packets<'_> {
    /// Ends the message with a closing packet: `close` of the packets of an empty payload on the
    /// same Group and Stream ID.
    fn end_with(&mut self, close: fn(ump::Sysex8Packets<'static>) -> Ump) -> Ump {
        self.ended = true;
        close(ump::Sysex8Packets::new(self.group, self.stream.id, &[]))
    }

    /// End the message with the abort of section 7.8.1: an End with all data
    /// bytes zero and `# of bytes` `0xF`, for "the previous data is an
    /// incomplete message, or the resulting quality of previous data is
    /// unknown". The Stream ID is free again. Written after the packets
    /// yielded so far.
    pub fn abort(mut self) -> Ump {
        self.end_with(ump::Sysex8Packets::abort)
    }

    /// End the message early (section 7.8.1): an End with all data bytes zero
    /// and `# of bytes` `0x1`, for "the Sender knows that the previous data in
    /// the SysEx8 message is valid"; the Stream ID alone is valid and no
    /// further data is included. The Stream ID is free again. Written after
    /// the packets yielded so far.
    pub fn end_early(mut self) -> Ump {
        self.end_with(ump::Sysex8Packets::end_early)
    }
}

impl Drop for Sysex8Packets<'_> {
    fn drop(&mut self) {
        if self.started && !self.ended && self.packets.len() != 0 {
            let mut owed = self.stream.ids.owed.get();
            owed[usize::from(self.stream.id.get())] = Some(self.group);
            self.stream.ids.owed.set(owed);
            self.stream.keep = true;
        }
    }
}

impl ExactSizeIterator for Sysex8Packets<'_> {}
impl FusedIterator for Sysex8Packets<'_> {}
