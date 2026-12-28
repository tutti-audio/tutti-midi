//! [`Sender`] and [`Receiver`]: the two halves of a [`VirtualEndpoint`](crate::VirtualEndpoint),
//! which can move to other threads.

use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use crate::core::Owner;
use crate::input_state::InputState;
use crate::{Arrival, Error, Output};

/// The sending half of a [`VirtualEndpoint`](crate::VirtualEndpoint), usable from any thread.
///
/// Like [`std::sync::mpsc::Sender`], it is cloned freely and is `Send` and `Sync`. When the
/// [`VirtualEndpoint`](crate::VirtualEndpoint) is closed or dropped, the device is removed and a
/// send returns [`Error::Closed`].
///
/// # Examples
///
/// Send a MIDI 2.0 Note On from another thread:
///
/// ```no_run
/// use tutti_midi_os::tutti_ump::Ump;
///
/// # fn demo(published: &tutti_midi_os::VirtualEndpoint) -> Result<(), tutti_midi_os::Error> {
/// let sender = published.sender();
/// let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
/// std::thread::spawn(move || sender.send(&[note_on]))
///     .join()
///     .expect("the thread ran")?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct Sender {
    pub(crate) output: Arc<Output>,
}

impl Sender {
    /// Sends `packets` now to the applications that read the device.
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux this calls `snd_seq_ump_event_output_direct`, as an output does. On macOS it calls
    /// `MIDIReceivedEventList`, once for each packet, and if one call fails the packets after it
    /// are counted as lost.
    ///
    /// # Errors
    ///
    /// As [`Output::send`](crate::Output::send).
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
    pub fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        self.output.send(packets)
    }

    /// Schedules `packets` to be sent at `at`, a time of the client's clock.
    ///
    /// # Errors
    ///
    /// As [`Output::send_at`](crate::Output::send_at).
    ///
    /// # Examples
    ///
    /// # Examples
    ///
    /// A note now, and its Note Off half a second later:
    ///
    /// ```no_run
    /// use std::time::Duration;
    /// use tutti_midi_os::tutti_ump::{Instant, Ump};
    ///
    /// # fn demo(client: &tutti_midi_os::Client, device: &tutti_midi_os::virtual_endpoint::Sender) -> Result<(), Box<dyn std::error::Error>> {
    /// // Middle C pressed, then released.
    /// let note_on = Ump::masked([0x2090_3C64, 0, 0, 0]);
    /// let note_off = Ump::masked([0x2080_3C00, 0, 0, 0]);
    /// let now: Instant = client.now();
    /// device.send_at(now, &[note_on])?;
    /// device.send_at(now + Duration::from_millis(500), &[note_off])?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<Vec<Ump>>> {
        self.output.send_at(at, packets)
    }

    /// Returns `true` if the device's protocol takes `packet`. See
    /// [`Output::takes`](crate::Output::takes).
    #[must_use]
    pub fn takes(&self, packet: Ump) -> bool {
        self.output.takes(packet)
    }

    /// Returns how many packets the crate itself is keeping for [`send_at`](Self::send_at).
    ///
    /// It is 0 where the system keeps them.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.output.scheduled()
    }

    /// Returns how many packets were accepted and then not sent. See
    /// [`Output::unsent`](crate::Output::unsent).
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.output.unsent()
    }

    /// Returns `true` if the device was closed, delivery failed, or the client is closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.output.is_closed()
    }

    /// Returns the error that ended the device, if one did.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.output.error()
    }
}

/// The receiving half of a [`VirtualEndpoint`](crate::VirtualEndpoint), usable from any thread.
///
/// It is `Send` and `Sync` and can be cloned. The clones read one queue, so each arrival goes to
/// one of them.
///
/// # Examples
///
/// Read on another thread:
///
/// ```no_run
/// # fn demo(published: &tutti_midi_os::VirtualEndpoint) {
/// let receiver = published.receiver();
/// std::thread::spawn(move || {
///     while let Some(arrival) = receiver.next_event() {
///         println!("{:?}", arrival.ump);
///     }
/// });
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct Receiver {
    pub(crate) input: Arc<InputState>,
    pub(crate) owner: Arc<Owner>,
}

impl Receiver {
    /// Removes and returns the oldest [`Arrival`] another application wrote, or `None` if there is
    /// none.
    ///
    /// It never waits.
    pub fn next_event(&self) -> Option<Arrival> {
        self.input.arrivals.pop()
    }

    /// Returns how many arrivals were lost. See
    /// [`VirtualEndpoint::losses`](crate::VirtualEndpoint::losses).
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.input.losses()
    }

    /// Returns `true` if the device was closed, delivery failed, or the client is closed.
    ///
    /// [`error`](Self::error) says why, if an error ended it.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.input.status.is_closed() || self.owner.core.is_closed()
    }

    /// Returns the error that ended the device, if one did.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.input
            .status
            .error()
            .or_else(|| self.owner.core.status.error())
    }
}
