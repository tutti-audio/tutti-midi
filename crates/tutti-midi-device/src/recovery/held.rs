//! What a source has started: the notes it holds ([`Held`], [`NoteKeySet`]) and the
//! controller values it has set ([`HeldControllers`]).

use alloc::boxed::Box;

use super::NoteKey;
use tutti_ump::{MidiGroup, Ump};
use tutti_units::Messages;

mod controllers;
mod keys;

pub use controllers::HeldControllers;
pub(crate) use controllers::returns_control_to_rest;
pub use keys::{NoteKeySet, NoteKeySetIter};

/// Returned by [`Held::release`] and [`HeldControllers::release`] when `accept` refused a message.
///
/// Every message `accept` took is already forgotten; the rest are still tracked, so call `release`
/// again when the receiver has room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[error("a release was refused after {} were taken", .taken.get())]
#[non_exhaustive]
pub struct ReleaseError {
    /// How many messages the receiver took before it refused one.
    pub taken: Messages,
}

impl ReleaseError {
    pub(crate) const fn new(taken: Messages) -> Self {
        Self { taken }
    }
}

/// The notes, pedals and pitch bend that one MIDI sender has switched on and not yet switched off.
///
/// Pass every message the sender transmits to [`observe`](Self::observe). When the sender goes
/// away (a cable is pulled, a network session ends) call [`release`](Self::release). It produces
/// the messages that switch everything back off: a MIDI 2.0 Note Off for each sounding note, a
/// pedal-up for each pedal that is down (controllers 64 to 67 and 69) and a centred pitch bend
/// for each bend that is off centre, the last two in the protocol they were sent in.
///
/// [`new`](Self::new) allocates about 5 KiB of tables (4 KiB of notes and 1 KiB of controllers);
/// nothing else allocates.
///
/// # Why release does not send All Notes Off
///
/// Several senders can share a channel, so a channel-wide message from one would also end the
/// notes and reset the pitch bend of the others. The MIDI 1.0 Detailed Specification (4.2.1) also
/// says a receiver need not understand All Notes Off and that notes should first be turned off by
/// individual Note-Off messages. Notes are released before controllers because a pedal that is
/// down keeps a note sounding after its Note Off (Appendix A-5), so the pedal-up lets go of the
/// notes just ended. RP-015 (Reset All Controllers) names the pedals and the pitch bend
/// as what returns to its normal position.
///
/// # Examples
///
/// ```
/// use tutti_midi_device::Held;
/// use tutti_ump::Ump;
///
/// let mut held = Held::new();
/// held.observe(Ump::masked([0x2090_3c64, 0, 0, 0])); // Note On, group 0, channel 0, key 60
/// let mut offs = Vec::new();
/// held.release(None, |ump| { offs.push(ump); true }).unwrap();
/// assert_eq!(offs, [Ump::masked([0x4080_3c00, 0, 0, 0])]); // a MIDI 2.0 Note Off
/// assert!(held.is_empty());
/// ```
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Held {
    keys: Box<NoteKeySet>,
    controllers: Box<HeldControllers>,
}

impl core::fmt::Debug for Held {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Held")
            .field("notes", &self.keys.len())
            .field("controllers", &self.controllers.len())
            .finish()
    }
}

impl Held {
    /// Creates a `Held` that tracks nothing.
    ///
    /// This allocates the tables (about 5 KiB); no other method allocates.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the notes that have been started and not ended.
    #[must_use]
    pub fn keys(&self) -> &NoteKeySet {
        &self.keys
    }

    /// Stops tracking `key` without producing a Note Off, for a note that ended some other way,
    /// for example because the sender reset its Group.
    ///
    /// Returns `true` if it was tracked.
    pub fn remove(&mut self, key: NoteKey) -> bool {
        self.keys.remove(key)
    }

    /// Returns the pedals and pitch bends that are away from rest.
    #[must_use]
    pub fn controllers(&self) -> &HeldControllers {
        &self.controllers
    }

    /// Returns `true` if no note, pedal or pitch bend is tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.controllers.is_empty()
    }

    /// Stops tracking everything and produces no messages.
    pub fn clear(&mut self) {
        self.keys.clear();
        self.controllers.clear();
    }

    /// Also tracks everything `other` tracks, to combine the senders that feed one input.
    pub fn union_with(&mut self, other: &Self) {
        self.keys.union_with(&other.keys);
        self.controllers.union_with(&other.controllers);
    }

    /// Updates the record from a message the sender transmitted.
    ///
    /// A Note On starts tracking its note; a Note Off (or a MIDI 1.0 Note On with velocity 0)
    /// stops it. A pedal that goes down or a pitch bend that leaves the centre is tracked until
    /// it returns. Any other message, and a packet that does not decode, is ignored.
    #[inline]
    pub fn observe(&mut self, ump: impl Into<Ump>) {
        let Ok(message) = ump.into().decode() else {
            return;
        };
        if let Some((address, note)) = message.started_note() {
            self.keys.insert(NoteKey::new(address, note));
        }
        if let Some((address, note)) = message.ended_note() {
            self.keys.remove(NoteKey::new(address, note));
        }
        self.controllers.fold(message);
    }

    /// Passes `accept` each message that switches off something still tracked, notes first (in
    /// key order) and then controllers, and stops tracking what `accept` takes by returning `true`.
    ///
    /// `group` limits this to one Group, which is one cable of a UMP device (M2-104 2.1.2);
    /// `None` releases every Group. If `accept` returns `false` (for example because its queue is
    /// full) the call stops, and that message and every later one stay tracked, so you can call
    /// it again. This does not allocate.
    ///
    /// # Errors
    ///
    /// [`ReleaseError`] when `accept` refused one, with how many it took first.
    ///
    /// # Examples
    ///
    /// A queue with room for one message refuses the second; a later call finishes the job:
    ///
    /// ```
    /// use tutti_midi_device::Held;
    /// use tutti_ump::Ump;
    ///
    /// let mut held = Held::new();
    /// held.observe(Ump::masked([0x2090_3c64, 0, 0, 0])); // Note On, key 60
    /// held.observe(Ump::masked([0x2090_4064, 0, 0, 0])); // Note On, key 64
    ///
    /// let mut queue = Vec::new();
    /// let refused = held
    ///     .release(None, |ump| {
    ///         if queue.is_empty() {
    ///             queue.push(ump);
    ///             true
    ///         } else {
    ///             false
    ///         }
    ///     })
    ///     .unwrap_err();
    /// assert_eq!(refused.taken.get(), 1);
    /// assert!(!held.is_empty());
    ///
    /// held.release(None, |ump| {
    ///     queue.push(ump);
    ///     true
    /// })
    /// .unwrap();
    /// assert_eq!(queue.len(), 2);
    /// assert!(held.is_empty());
    /// ```
    pub fn release(
        &mut self,
        group: Option<MidiGroup>,
        mut accept: impl FnMut(Ump) -> bool,
    ) -> Result<(), ReleaseError> {
        let mut taken = Messages::ZERO;
        let mut next = self.keys.first();
        while let Some(key) = next {
            next = self.keys.next_after(key);
            if group.is_some_and(|g| key.address().group != g) {
                continue;
            }
            if !accept(key.note_off()) {
                return Err(ReleaseError::new(taken));
            }
            self.keys.remove(key);
            taken += Messages::new(1);
        }
        self.controllers
            .release(group, accept)
            .map_err(|refused| ReleaseError::new(taken + refused.taken))
    }
}

#[cfg(test)]
mod tests;
