//! [`VirtualEndpoint`]: a virtual UMP Endpoint this process publishes.

use std::any::Any;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::discovery::Endpoint;
use tutti_ump::function_block::Number;
use tutti_ump::stream::Protocol;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};

use crate::core::Owner;
use crate::custom::{InputSink, OutputSink, Publish, VirtualEndpointInterface};
use crate::input_state::InputState;
use crate::output_state::OutputState;
use crate::packet_filter::PacketFilter;
use crate::status::Status;
use crate::virtual_endpoint::{Receiver, Sender};
use crate::{Arrival, Error, Output, PortId};

/// A device that your program pretends to be, which other applications see as a MIDI port.
///
/// [`Client::publish`](crate::Client::publish) makes one. What other
/// applications write to it, you read with [`next_event`](Self::next_event); what you
/// [`send`](Self::send), they read. MIDI 2.0 calls such a device a *UMP Endpoint*.
///
/// It works like an [`Input`](crate::Input) and an [`Output`] in one, with the same counts.
/// Dropping it, or [`close`](Self::close), removes the device from the system.
///
/// # Examples
///
/// Echo back whatever other applications send:
///
/// ```no_run
/// # fn echo(published: tutti_midi_os::VirtualEndpoint) -> Result<(), tutti_midi_os::Error> {
/// while let Some(arrival) = published.next_event() {
///     published.send(&[arrival.ump])?;
/// }
/// published.close()?;
/// # Ok(())
/// # }
/// ```
///
/// [`Client::publish`](crate::Client::publish) shows how to make one.
///
/// # Using it from another thread
///
/// The value stays on the thread that published it, which must be the main thread. Its packets do
/// not have to: [`sender`](Self::sender) gives a [`Sender`] and [`receiver`](Self::receiver) a
/// [`Receiver`], which can be cloned and moved to other threads, like the halves of a
/// [`std::sync::mpsc`] channel. A send may take a lock, so call it from a thread that may.
///
/// `VirtualEndpoint` is neither `Send` nor `Sync` on any target, because Apple documents Core
/// MIDI's `MIDIUMPMutableEndpoint` as a main-thread object:
///
/// ```compile_fail,E0277
/// fn is_send<T: Send>() {}
/// is_send::<tutti_midi_os::VirtualEndpoint>();
/// ```
///
/// ```compile_fail,E0277
/// fn is_sync<T: Sync>() {}
/// is_sync::<tutti_midi_os::VirtualEndpoint>();
/// ```
///
/// ```
/// fn is_send_and_sync<T: Send + Sync>() {}
/// is_send_and_sync::<tutti_midi_os::virtual_endpoint::Sender>();
/// is_send_and_sync::<tutti_midi_os::virtual_endpoint::Receiver>();
/// ```
///
/// # Platform-specific behavior
///
/// Linux and macOS can publish one; Windows and web browsers cannot.
///
/// An Endpoint says who it is: [`Client::publish`](crate::Client::publish) refuses one with no
/// Device Identity, on every system.
#[derive(Debug)]
pub struct VirtualEndpoint {
    receiver: Receiver,
    sender: Sender,
    port: PortId,
    protocol: Protocol,
    blocks: Vec<Number>,
    release: ReleaseOnDrop,
    /// Makes the type neither `Send` nor `Sync` whatever the backend's object is.
    _main: PhantomData<*const ()>,
}

/// The backend's Endpoint object, and the owner it lets go through when it drops.
#[derive(Debug)]
struct ReleaseOnDrop {
    backend: Box<dyn VirtualEndpointInterface>,
    /// The half that sends, which other threads may still hold.
    output: Arc<Output>,
    owner: Arc<Owner>,
}

impl Drop for ReleaseOnDrop {
    /// Has the backend let go of the Endpoint and of the half that sends (`release`, which does
    /// nothing the second time), as [`close`](VirtualEndpoint::close) does, without waiting: a
    /// [`Sender`] that outlives the Endpoint is refused as closed.
    fn drop(&mut self) {
        self.output.release_shared();
        self.owner.core.guarded(|| self.backend.release());
    }
}

impl VirtualEndpoint {
    pub(crate) fn open(
        owner: &Arc<Owner>,
        main: MainThreadMarker,
        endpoint: &Endpoint,
    ) -> Result<Self, Error> {
        let core = &owner.core;
        if endpoint.identity().is_none() {
            return Err(Error::NoDeviceIdentity);
        }
        let protocol = endpoint.protocol();
        let status = Arc::new(Status::default());
        let input = Arc::new(InputState::new(
            core.settings.event_capacity,
            Arc::clone(&status),
            PacketFilter::new(
                Some(protocol),
                owner.interface.capabilities().is_byte_stream(),
            ),
        ));
        let output = Arc::new(OutputState::new(status));
        let published = owner
            .interface
            .publish(Publish::new(
                main,
                endpoint,
                InputSink::new(Arc::clone(core), Arc::clone(&input)),
                OutputSink::new(Arc::clone(core), Arc::clone(&output)),
            ))
            .map_err(Error::into_backend_error)?;
        owner.release_output(&published.output.0);
        if core.is_closed() {
            return Err(Error::Closed);
        }
        let sender_output = Arc::new(Output::new(
            Arc::clone(owner),
            output,
            published.output.0,
            published.port,
            Some(protocol),
        ));
        Ok(Self {
            receiver: Receiver {
                input,
                owner: Arc::clone(owner),
            },
            sender: Sender {
                output: Arc::clone(&sender_output),
            },
            port: published.port,
            protocol,
            blocks: endpoint.number_of_function_blocks().ids().collect(),
            release: ReleaseOnDrop {
                backend: published.endpoint,
                output: Arc::clone(&sender_output),
                owner: Arc::clone(owner),
            },
            _main: PhantomData,
        })
    }

    /// Returns the object your own backend made for this device, if it is a `T`.
    ///
    /// It looks first at the Endpoint object, then at the half that sends, as returned from
    /// [`publish`](crate::custom::ClientInterface::publish). Returns `None` for a built-in backend
    /// or another type.
    #[must_use]
    pub fn as_custom<T: std::any::Any>(&self) -> Option<&T> {
        (&*self.release.backend as &dyn Any)
            .downcast_ref()
            .or_else(|| self.sender.output.backend_as_any().downcast_ref())
    }

    /// Returns a [`Sender`], which can send from another thread.
    #[must_use]
    pub fn sender(&self) -> Sender {
        self.sender.clone()
    }

    /// Returns a [`Receiver`], which can read from another thread.
    ///
    /// Every receiver of a device reads the same queue, so each arrival goes to the one that reads
    /// it first.
    #[must_use]
    pub fn receiver(&self) -> Receiver {
        self.receiver.clone()
    }

    /// Removes and returns the oldest [`Arrival`] another application wrote, or `None` if there is
    /// none.
    ///
    /// Like [`std::sync::mpsc::Receiver::try_recv`], it never waits.
    pub fn next_event(&self) -> Option<Arrival> {
        self.receiver.next_event()
    }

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
        self.sender.send(packets)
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
    /// # fn demo(client: &tutti_midi_os::Client, device: &tutti_midi_os::VirtualEndpoint) -> Result<(), Box<dyn std::error::Error>> {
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
        self.sender.send_at(at, packets)
    }

    /// Returns the numbers of the Function Blocks (parts of the device) that other applications
    /// see.
    ///
    /// They are in block order.
    ///
    /// # Platform-specific behavior
    ///
    /// Core MIDI numbers the blocks itself.
    #[must_use]
    pub fn blocks(&self) -> &[Number] {
        &self.blocks
    }

    /// Returns the id that other applications connect to.
    ///
    /// A client never lists its own ports, so this id is not in
    /// [`Client::ports`](crate::Client::ports) and
    /// [`Client::open_input`](crate::Client::open_input) does not take it.
    #[must_use]
    pub fn port(&self) -> PortId {
        self.port
    }

    /// Returns the protocol the device speaks.
    #[must_use]
    pub fn protocol(&self) -> Protocol {
        self.protocol
    }

    /// Returns how many arrivals were lost.
    ///
    /// An arrival is lost if the queue was full, if the system's data was unreadable or invalid, or
    /// if the device's protocol does not use it. The count only grows, and what arrives after the
    /// close is not counted.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.receiver.losses()
    }

    /// Returns how many packets the crate itself is keeping for [`send_at`](Self::send_at).
    ///
    /// It is 0 where the system keeps them.
    #[must_use]
    pub fn scheduled(&self) -> usize {
        self.sender.scheduled()
    }

    /// Returns how many packets were accepted and then not sent. See
    /// [`Output::unsent`](crate::Output::unsent).
    #[must_use]
    pub fn unsent(&self) -> Losses {
        self.sender.unsent()
    }

    /// Returns `true` if the device is gone: it was closed, delivery failed, or the client is
    /// closed.
    ///
    /// [`error`](Self::error) says why, if an error ended it.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    /// Returns the error that ended the device, if one did.
    ///
    /// The [`Builder::notify`](crate::Builder::notify) function is called when it happens.
    #[must_use]
    pub fn error(&self) -> Option<Error> {
        self.sender.error()
    }

    /// Waits for scheduled packets to be sent, then removes the device from the system.
    ///
    /// Each of the two waits is at most [`Builder::close_timeout`](crate::Builder::close_timeout),
    /// so the call can take twice that.
    ///
    /// # Platform-specific behavior
    ///
    /// On macOS scheduled packets cannot be taken back: at the limit they are counted as lost, and
    /// may still be delivered.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still waiting, or the device is still there, at the
    /// limit.
    ///
    /// # Examples
    ///
    /// See the [type's example](Self#examples).
    pub fn close(self) -> Result<(), Error> {
        let sent = self.sender.output.close_shared();
        // Senders may outlive the Endpoint: the backend lets go of what they hold.
        self.sender.output.release_shared();
        let released = self
            .release
            .owner
            .core
            .guarded_close(|| self.release.backend.close());
        sent.and(released)
    }
}
