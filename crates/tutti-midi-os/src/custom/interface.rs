//! The traits a backend implements.

use std::any::Any;
use std::fmt::Debug;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use tutti_ump::{Instant, Ump};

use super::{OpenInput, OpenOutput, Publish, VirtualEndpointHandle};
use crate::{Capabilities, Error};

/// A value that can be seen as a `&dyn Any`, so that a handle can be given back as the type the
/// backend made it (`Client::as_custom` and its siblings).
///
/// Every `'static` type has it.
pub trait AsAny {
    /// `self` as a `&dyn Any`.
    fn as_any(&self) -> &dyn Any;
}

impl<T: Any> AsAny for T {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `Send` and `Sync` on every target except `wasm32-unknown-unknown`, where it asks for neither.
///
/// A browser's MIDI objects (`web_sys`) cannot cross threads, so a backend for the web has handles
/// that are neither. This trait is how [`CommonTraits`] asks for `Send` and `Sync` where threads
/// exist, and for nothing where they do not; on the web, [`Client`](crate::Client),
/// [`Input`](crate::Input), [`Output`](crate::Output) and the halves of a
/// [`VirtualEndpoint`](crate::VirtualEndpoint) are therefore neither `Send` nor `Sync`, and
/// [`Context::spawn`](crate::custom::Context::spawn) is [`Error::Unsupported`]. Everywhere else they
/// are both, as their documentation says. The [`VirtualEndpoint`](crate::VirtualEndpoint) itself is
/// neither on any target.
///
/// Every type has it where it asks for nothing, and every `Send + Sync` type has it elsewhere.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub trait WasmNotSendSync: Send + Sync {}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
impl<T: Send + Sync> WasmNotSendSync for T {}

/// `Send` and `Sync` on every target except `wasm32-unknown-unknown`, where it asks for neither.
///
/// See the other definition of this trait, which is the one native targets build.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub trait WasmNotSendSync {}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
impl<T> WasmNotSendSync for T {}

/// What every backend type is: `Any`, `Debug` and [`WasmNotSendSync`] (`Send` and `Sync` except on
/// the web), so that a [`Client`](crate::Client) and its handles are `Send` and `Sync` as they
/// document, where threads exist.
///
/// Every type that is `Debug`, `'static` and [`WasmNotSendSync`] has it.
pub trait CommonTraits: AsAny + Any + Debug + WasmNotSendSync {}

impl<T: AsAny + Any + Debug + WasmNotSendSync> CommonTraits for T {}

/// A backend: the connection to a MIDI system that a [`Client`](crate::Client) stands on.
///
/// [`Builder::custom`](crate::Builder::custom) takes a function that makes one from a
/// [`Context`](crate::custom::Context). The client calls these methods on the thread that called
/// its own (`Client::open_input`, `Client::publish`, a close or a drop), and two threads may call at
/// once, so they take `&self`. See the [module](crate::custom) for what the client does for the
/// backend and what the backend must do.
///
/// Only [`open_input`](Self::open_input) and [`open_output`](Self::open_output) are required; what
/// a later version of this crate adds is a method with a default, and each call takes a request
/// struct that can gain what a later version needs.
///
/// # Examples
///
/// See the [module](crate::custom) for a complete backend.
pub trait ClientInterface: CommonTraits {
    /// Opens the port of `request` for input, and delivers what it sends to the request's sink.
    ///
    /// The port is a listed port that allows input, in the protocol it is in: the client has
    /// checked that the client is open, that the first listing is complete, that the port is
    /// listed and that it allows input, and has noted the handle as open on the port, so that a
    /// [`Listing`](crate::custom::Listing) without the port while this call runs ends the input with
    /// [`Error::NotFound`] by itself. Delivery may start before this returns. After it returns, the
    /// client checks that it is still open; if a close came meanwhile, it calls
    /// [`release`](InputInterface::release) of the handle and refuses the open with
    /// [`Error::Closed`].
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if the port went away or changed owner since it was listed,
    /// [`Error::ResourceBusy`] if another application holds it, [`Error::Os`] for a failed call of
    /// the system, and the other variants where they say what happened. An error only the crate
    /// gives ([`Error::NotReady`], [`Error::WrongDirection`], [`Error::NoMidi1Form`],
    /// [`Error::InvalidInput`]) is reported as the backend's mistake, an [`Error::Os`].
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
    /// [`Capabilities::virtual_endpoint`] as `false`.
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
    /// has been let go by its own [`release`](InputInterface::release). It wakes the threads the
    /// backend started and waits for them ([`SpawnedThread::join`](crate::custom::SpawnedThread::join),
    /// bounded by [`Settings::close_timeout`](crate::custom::Settings::close_timeout)), and for
    /// nothing else the system owes. A panic of it is contained and ends the client with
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
    /// refuses to close it. A panic of it is contained and is [`Error::Panicked`].
    fn close(&self) -> Result<(), Error>;

    /// Lets go of the system's object without waiting, because the client closes or the handle is
    /// dropped: the port is free for other applications and nothing is delivered to a client that
    /// is closed. It does nothing the second time, may come after [`close`](Self::close), and takes
    /// no lock for a wait. A panic of it is contained and ends the client with [`Error::Panicked`].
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
pub trait VirtualEndpointInterface: AsAny + Any + Debug {
    /// Removes the Endpoint from the system, and waits until it is gone, for at most
    /// [`Settings::close_timeout`](crate::custom::Settings::close_timeout).
    ///
    /// The Endpoint's state is closed already, so the sink takes nothing more. It may be called after
    /// [`release`](Self::release), and then has nothing to remove.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] at the bound ([`Error::timed_out`]), and [`Error::Os`] where the system
    /// refuses. A panic of it is contained and is [`Error::Panicked`].
    fn close(&self) -> Result<(), Error>;

    /// Lets go of the system's object without waiting, because the
    /// [`VirtualEndpoint`](crate::VirtualEndpoint) is dropped. It does nothing the second time, and
    /// may come after [`close`](Self::close). A panic of it is contained and ends the client with
    /// [`Error::Panicked`].
    ///
    /// The default does nothing: a backend whose Endpoint ends with the value needs no release.
    fn release(&self) {}
}

/// A port opened for output: the backend's half of an [`Output`](crate::Output).
///
/// The client has refused, before a call reaches this handle, a packet with no MIDI 1.0 form on a
/// MIDI 1.0 port, an empty call, and any call on a closed output; `send` and `send_at` see only
/// what the port can take.
pub trait OutputInterface: CommonTraits {
    /// Sends `packets` now, in order. It never waits.
    ///
    /// A destination that is full takes a prefix of whole messages: the call returns
    /// [`Error::WouldBlock`] with the packets taken, fewer than `packets` has. A message the
    /// destination fills inside is taken whole, its tail counted with
    /// [`OutputSink::lose`](crate::custom::OutputSink::lose), because its head cannot be sent twice.
    /// A `WouldBlock` that claims more than `packets` has, or all of it, is reported as the
    /// backend's mistake.
    ///
    /// # Errors
    ///
    /// [`Error::WouldBlock`] as above, [`Error::Closed`] if the system closed the port (the
    /// output then reads closed, with [`Error::Closed`] as its error unless it has one), and
    /// [`Error::Os`] for a failed call of the system.
    fn send(&self, packets: &[Ump]) -> Result<(), Error>;

    /// Sends `packets` at `at`, an instant of the client's clock
    /// ([`Context::now`](crate::custom::Context::now)); one already past is sent now. All of them or
    /// none. It never waits.
    ///
    /// The default holds nothing for later and refuses every call, so a backend that cannot send
    /// by time reports it by name.
    ///
    /// # Errors
    ///
    /// [`TrySendError::Full`] if the call cannot be held whole (the backend's capacity is reached,
    /// or `at` is beyond what it schedules), and [`TrySendError::Disconnected`] if the output
    /// has ended (the output then reads closed, with [`Error::Closed`] as its error unless it has
    /// one). A failure of the system ends the output with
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
    /// [`OutputSink::lose`](crate::custom::OutputSink::lose). A panic of it is contained and is
    /// [`Error::Panicked`].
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

impl InputHandle {
    /// A handle on `input`.
    #[must_use]
    pub fn new(input: impl InputInterface) -> Self {
        Self(Arc::new(input))
    }
}

impl<T: InputInterface> From<T> for InputHandle {
    fn from(input: T) -> Self {
        Self::new(input)
    }
}

/// An opened output, as a backend hands it to the client.
///
/// Made from any [`OutputInterface`] (`OutputHandle::from(value)`).
#[derive(Debug)]
pub struct OutputHandle(pub(crate) Arc<dyn OutputInterface>);

impl OutputHandle {
    /// A handle on `output`.
    #[must_use]
    pub fn new(output: impl OutputInterface) -> Self {
        Self(Arc::new(output))
    }
}

impl<T: OutputInterface> From<T> for OutputHandle {
    fn from(output: T) -> Self {
        Self::new(output)
    }
}
