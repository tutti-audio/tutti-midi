//! What a source has started: the notes it holds ([`Held`], [`KeyBitset`]) and the
//! controller values it has set ([`HeldControllers`]).

use alloc::boxed::Box;

use crate::{NoteKey, NoteKeyEvent};
use tutti_ump::{MidiGroup, Ump};
use tutti_units::Messages;

mod controllers;
mod keys;

pub use controllers::HeldControllers;
pub use keys::{KeyBitset, KeyBitsetIter};

/// A receiver refused a release: what it took stays ended, the rest stays held.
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

/// What a source has started and not ended: the notes down and the controllers
/// (the hold pedals and the pitch bend) off their normal position. Whoever sits
/// on a source's edge folds every message the source sent into it
/// ([`observe`](Self::observe)) and, when the source ends, lets go of what it
/// held as the messages that end it ([`release`](Self::release)).
///
/// **What a release sends, and why not All Notes Off.** Per held key a MIDI
/// 2.0 Note Off at velocity 0, whatever protocol started the note; then, for each hold pedal
/// (CC 64, 66, 67, 69) that is down a pedal-up and for each pitch bend off
/// centre a centred bend, in the protocol it was sent in. Nothing channelwide
/// (CC 120, 121, 123): a channel is shared, because several sources merge into
/// one listener's fan-in, so a channelwide message from one source would end
/// another's notes and reset another's wheel. MIDI 1.0 Detailed Specification
/// 4.2.1 also says that recognising All Notes Off is not required of a
/// receiver and that notes should first be turned off by individual Note-Off
/// messages (p. 24), so the individual offs are what every receiver
/// understands. The notes come first and the controllers after, because a pedal
/// that is down holds a note through a Note Off or All Notes Off until it is
/// released (Appendix A-5), so the pedal-up lets go of the notes just ended;
/// p. 31 (Stop) and RP-015 (Reset All Controllers) name the pedals and the
/// pitch wheel as what returns to its normal position.
///
/// A release may be asked for one Group: a Group is one cable of a device
/// (M2-104 section 2.1.2, Appendix B.1), and what Active Sensing or a System
/// Reset says of a cable is about that cable's Group.
///
/// The tables are boxed, 4 KiB of keys and 1 KiB of controllers, allocated in
/// [`new`](Self::new). Nothing else allocates.
///
/// ```
/// use tutti_midi_state::Held;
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
    keys: Box<KeyBitset>,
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
    /// Nothing held. Control thread: allocates.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The notes down.
    #[must_use]
    pub fn keys(&self) -> &KeyBitset {
        &self.keys
    }

    /// Forgets `key` without sending its Note Off: the source's note is gone by
    /// some other way (a device reset on its Group). Whether it was held.
    pub fn forget_key(&mut self, key: NoteKey) -> bool {
        self.keys.remove(key)
    }

    /// The controllers off their normal position.
    #[must_use]
    pub fn controllers(&self) -> &HeldControllers {
        &self.controllers
    }

    /// Whether nothing is held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.controllers.is_empty()
    }

    /// Forgets everything held, sending nothing.
    pub fn clear(&mut self) {
        self.keys.clear();
        self.controllers.clear();
    }

    /// Adds everything `other` holds.
    pub fn union_with(&mut self, other: &Self) {
        self.keys.union_with(&other.keys);
        self.controllers.union_with(&other.controllers);
    }

    /// Folds in a message the source sent. A note on starts its key (and a
    /// note off ends it, a MIDI 1.0 Note On at velocity 0 included); a pedal
    /// or bend off its normal position is held, and back at it is let go.
    /// Anything else changes nothing.
    #[inline]
    pub fn observe(&mut self, ump: impl Into<Ump>) {
        let Ok(message) = ump.into().decode() else {
            return;
        };
        match NoteKeyEvent::try_from(&message) {
            Ok(NoteKeyEvent::On(key)) => {
                self.keys.insert(key);
            }
            Ok(NoteKeyEvent::Off(key)) => {
                self.keys.remove(key);
            }
            Ok(NoteKeyEvent::Sustain { .. }) | Err(_) => {}
        }
        self.controllers.fold(message);
    }

    /// Hands `accept` the message that ends each thing held (all of `group`'s
    /// Group, or every Group's for `None`): each note's Note Off in key order,
    /// then each controller's return, and forgets what `accept` takes
    /// (`true`). Stops at the first it refuses (`false`), which stays held with
    /// everything after it, so a receiver with no room now is asked again.
    /// Allocates nothing.
    ///
    /// # Errors
    ///
    /// [`ReleaseError`] when `accept` refused one, with how many it took first.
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
