//! The traits a backend implements.

use std::any::Any;
use std::fmt::Debug;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_ump::{Instant, Ump};

use super::{OpenInput, OpenOutput, Publish, VirtualEndpointHandle, WasmNotSendSync};
use crate::{Capabilities, Error};

/// The supertraits of every backend trait: `Any`, `Debug` and [`WasmNotSendSync`] (`Send` and
/// `Sync` except on the web), so that a [`Client`](crate::Client) and its handles are `Send` and
/// `Sync` where threads exist.
///
/// Every `'static + Debug` type that is [`WasmNotSendSync`] implements it, so you never write the
/// impl.
pub trait CommonTraits: Any + Debug + WasmNotSendSync {}

impl<T: Any + Debug + WasmNotSendSync> CommonTraits for T {}

/// A backend: the connection to a MIDI system that a [`Client`](crate::Client) stands on.
///
/// [`Builder::custom`](crate::Builder::custom) takes a function that makes one from a
/// [`Context`](crate::custom::Context). The client calls these methods on the thread that called
/// its own (`Client::open_input`, `Client::publish`, a close or a drop), and two threads may call at
/// once, so they take `&self`. See the [module](crate::custom) for what the client does for the
/// backend and what the backend must do.
///
/// Only [`open_input`](Self::open_input) and [`open_output`](Self::open_output) are required; the
/// other methods have defaults. A method takes a request struct, so this crate can add a method or
/// a field to a request without breaking your backend.
///
/// # Examples
///
/// See the [module](crate::custom) for a complete backend.
pub trait ClientInterface: CommonTraits {
    /// Opens the port of `request` for input, and delivers what it sends to the request's sink.
    ///
    /// The port is a listed port that allows input, in the protocol it is in: the client has
    /// checked that the client is open, that the first listing is complete, that the port is
    /// listed and that it allows input, and has recorded that the port is in use, so that a
    /// [`Listing`](crate::custom::Listing) without the port while this call runs ends the input with
    /// [`Error::NotFound`] by itself. Delivery may start before this returns. After it returns, the
    /// client checks that it is still open; if a close came meanwhile, it calls
    /// [`release`](InputInterface::release) of the returned input and refuses the open with
    /// [`Error::Closed`].
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if the port went away or changed owner since it was listed,
    /// [`Error::ResourceBusy`] if another application holds it, [`Error::Os`] for a failed call of
    /// the system, and the other variants where they say what happened. An error only the crate
    /// gives ([`Error::NotReady`], [`Error::WrongDirection`], [`Error::NotInProtocol`],
    /// [`Error::NoByteStreamForm`], [`Error::InvalidInput`]) is reported as the backend's mistake, an [`Error::Os`].
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error>;

    /// Opens the port of `request` for output, which reports what it could not send to the
    /// request's sink.
    ///
    /// The same has been checked as for [`open_input`](Self::open_input), for output.
    ///
    /// # Errors
    ///
    /// As [`open_input`](Self::open_input).
    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error>;

    /// Publishes a virtual UMP Endpoint other applications see as a port, from the main thread
    /// ([`Publish::main`] proves it).
    ///
    /// The default refuses: the backend publishes none, and reports
    /// [`Capabilities::has_virtual_endpoint`] as `false`.
    ///
    /// # Errors
    ///
    /// [`Error::Unsupported`] by default; [`Error::TimedOut`] where a step is retried up to
    /// [`Settings::publish_timeout`](crate::custom::Settings::publish_timeout) and keeps being
    /// refused; [`Error::Os`] for a failed call of the system.
    fn publish(&self, request: Publish<'_>) -> Result<VirtualEndpointHandle, Error> {
        let _ = request;
        Err(Error::Unsupported(
            "this backend publishes no virtual Endpoint",
        ))
    }

    /// What this backend can do, as [`Client::capabilities`](crate::Client::capabilities) reports
    /// it. The default is none of it.
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    /// Stops what delivers to the client: the client is closing, by
    /// [`Client::close`](crate::Client::close) or because the last of the client and its handles
    /// was dropped, and its state is closed already
    /// ([`Context::is_closed`](crate::custom::Context::is_closed) is `true`, and the
    /// [`Stop`](crate::custom::Stop) of every thread the backend started is set).
    ///
    /// It is called once, from the thread that closes the client, after every handle still open
    /// has been released by its own [`release`](InputInterface::release). It wakes the threads the
    /// backend started and waits for them ([`SpawnedThread::join`](crate::custom::SpawnedThread::join),
    /// which gives up after [`Settings::close_timeout`](crate::custom::Settings::close_timeout)),
    /// and waits for nothing else. A panic in it is caught and ends the client with
    /// [`Error::Panicked`].
    ///
    /// # Errors
    ///
    /// A failure becomes the client's [`error`](crate::Client::error).
    fn close(&self) -> Result<(), Error> {
        Ok(())
    }
}

/// A port opened for input: the backend's half of an [`Input`](crate::Input).
///
/// What arrives is given to the [`InputSink`](crate::custom::InputSink) the port was opened with;
/// this handle only ends the input. Dropping the [`Input`](crate::Input) calls
/// [`release`](Self::release), so a backend sees a release after a close, or twice.
pub trait InputInterface: CommonTraits {
    /// Releases the port, and waits until the system has let go of it, for at most
    /// [`Settings::close_timeout`](crate::custom::Settings::close_timeout).
    ///
    /// The input's state is closed already, so the sink takes nothing more. It may be called after
    /// [`release`](Self::release), and then has nothing to let go of.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] at the bound ([`Error::timed_out`]), and [`Error::Os`] where the system
    /// refuses to close it. A panic in it is caught and becomes [`Error::Panicked`].
    fn close(&self) -> Result<(), Error>;

    /// Lets go of the system's object without waiting, because the client closes or the handle is
    /// dropped: the port is free for other applications and nothing is delivered to a client that
    /// is closed. It does nothing the second time, may come after [`close`](Self::close), and takes
    /// no lock for a wait. A panic in it is caught and ends the client with [`Error::Panicked`].
    ///
    /// The default does nothing: a backend whose delivery stops with the handle needs no release.
    fn release(&self) {}
}

/// A virtual Endpoint a backend published: the backend's half of a
/// [`VirtualEndpoint`](crate::VirtualEndpoint), without the half that sends.
///
/// Unlike every other interface of this module it asks for neither `Send` nor `Sync`: the system's
/// Endpoint object may belong to the main thread (Core MIDI's `MIDIUMPMutableEndpoint` does), and the
/// [`VirtualEndpoint`](crate::VirtualEndpoint) that holds it is neither `Send` nor `Sync` on any
/// target. Its methods run on the thread that published, which is the thread of the
/// [`MainThreadMarker`](crate::tutti_rt_main_thread::MainThreadMarker) of [`Publish::main`](crate::custom::Publish::main).
/// What arrives at the Endpoint goes to the [`InputSink`](crate::custom::InputSink) of the
/// [`Publish`] request, which is `Send`; what is sent goes through the
/// [`OutputInterface`] the backend gives with it, which is `Send` and `Sync`, so input and output
/// cross threads while the Endpoint does not.
pub trait VirtualEndpointInterface: Any + Debug {
    /// Removes the Endpoint from the system, and waits until it is gone, for at most
    /// [`Settings::close_timeout`](crate::custom::Settings::close_timeout).
    ///
    /// The Endpoint's state is closed already, so the sink takes nothing more. It may be called after
    /// [`release`](Self::release), and then has nothing to remove.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] at the bound ([`Error::timed_out`]), and [`Error::Os`] where the system
    /// refuses. A panic in it is caught and becomes [`Error::Panicked`].
    fn close(&self) -> Result<(), Error>;

    /// Lets go of the system's object without waiting, because the
    /// [`VirtualEndpoint`](crate::VirtualEndpoint) is dropped. It does nothing the second time, and
    /// may come after [`close`](Self::close). A panic in it is caught and ends the client with [`Error::Panicked`].
    ///
    /// The default does nothing: a backend whose Endpoint ends with the value needs no release.
    fn release(&self) {}
}

/// A port opened for output: the backend's half of an [`Output`](crate::Output).
///
/// Before a call reaches this object the client has refused a packet the port's Protocol does not
/// use (or, for a backend that reports a byte stream, that has no bytes), an empty call, and any
/// call on a closed output; `send` and `send_at` see only what the port can take.
pub trait OutputInterface: CommonTraits {
    /// Sends `packets` now, in order. It never waits.
    ///
    /// A destination that is full takes a prefix of whole messages: the call returns
    /// [`Error::WouldBlock`] with the packets taken, fewer than `packets` has. A message the
    /// destination fills inside is taken whole, its tail counted with
    /// [`OutputSink::lose`](crate::custom::OutputSink::lose), because its head cannot be sent twice.
    /// When that message is the last of the call, the call took every packet and returns `Ok(())`
    /// with the tail counted. A `WouldBlock` that claims more than `packets` has, or all of it, is
    /// reported as the backend's mistake.
    ///
    /// # Errors
    ///
    /// [`Error::WouldBlock`] as above, [`Error::Closed`] if the system closed the port (the
    /// output is then closed, and its `error` returns [`Error::Closed`] unless it already has
    /// another), and [`Error::Os`] for a failed call of the system.
    fn send(&self, packets: &[Ump]) -> Result<(), Error>;

    /// Sends `packets` at `at`, an instant of the client's clock
    /// ([`Context::now`](crate::custom::Context::now)); one already past is sent now. All of them or
    /// none. It never waits.
    ///
    /// The default refuses every call with [`TrySendError::Full`], so
    /// [`Output::send_at`](crate::Output::send_at) returns the packets unscheduled. Override it if
    /// the backend can send at a time.
    ///
    /// # Errors
    ///
    /// [`TrySendError::Full`] if the call cannot be taken whole (the backend's capacity is reached,
    /// or `at` is beyond what it schedules), and [`TrySendError::Disconnected`] if the output
    /// has ended (the output is then closed, and its `error` returns [`Error::Closed`] unless it
    /// already has another). A failure of the system ends the output with
    /// [`OutputSink::fail`](crate::custom::OutputSink::fail), after the backend's own locks are
    /// let go, before this returns `Disconnected`.
    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        let _ = (at, packets);
        Err(TrySendError::Full(()))
    }

    /// How many packets the backend holds for [`send_at`](Self::send_at): 0, the default, where
    /// the system holds them.
    fn scheduled(&self) -> usize {
        0
    }

    /// Waits for the packets scheduled with [`send_at`](Self::send_at) to be delivered, for at
    /// most [`Settings::close_timeout`](crate::custom::Settings::close_timeout), then releases the
    /// port.
    ///
    /// The output's state is closed already, so later calls of the client's are refused.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] if packets are still scheduled at the bound, carrying the packets
    /// given up on ([`Error::with_unsent`]), and [`Error::Os`] where the system cannot say how
    /// many it holds or refuses to close the port. The packets given up on are also counted with
    /// [`OutputSink::lose`](crate::custom::OutputSink::lose). A panic in it is caught and becomes [`Error::Panicked`].
    fn close(&self) -> Result<(), Error>;

    /// Lets go of the system's object without waiting, because the client closes or the handle is
    /// dropped, and counts what it discards. It does nothing the second time, and may come after
    /// [`close`](Self::close). The default does nothing.
    fn release(&self) {}
}

/// An opened input, as a backend hands it to the client.
///
/// Made from any [`InputInterface`] (`InputHandle::from(value)`), so what is inside stays the
/// crate's to change.
#[derive(Debug)]
pub struct InputHandle(pub(crate) Arc<dyn InputInterface>);

impl<T: InputInterface> From<T> for InputHandle {
    fn from(input: T) -> Self {
        Self(Arc::new(input))
    }
}

/// An opened output, as a backend hands it to the client.
///
/// Made from any [`OutputInterface`] (`OutputHandle::from(value)`).
#[derive(Debug)]
pub struct OutputHandle(pub(crate) Arc<dyn OutputInterface>);

impl<T: OutputInterface> From<T> for OutputHandle {
    fn from(output: T) -> Self {
        Self(Arc::new(output))
    }
}
