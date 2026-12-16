//! What a backend is asked to open, and what it gives back for a virtual Endpoint.

use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::discovery::Endpoint;
use tutti_ump::stream::Protocol;

use super::{InputSink, OutputHandle, OutputSink, VirtualEndpointInterface};
use crate::{Port, PortId};

/// What [`ClientInterface::open_input`](crate::custom::ClientInterface::open_input) is asked for:
/// the listed port, and the sink that takes what it sends.
///
/// `OpenInput` is `#[non_exhaustive]`: a later version of the crate may add what an open is told.
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenInput<'a> {
    port: &'a Port,
    sink: InputSink,
}

impl<'a> OpenInput<'a> {
    pub(crate) fn new(port: &'a Port, sink: InputSink) -> Self {
        Self { port, sink }
    }

    /// The port to open.
    #[must_use]
    pub fn port(&self) -> &'a Port {
        self.port
    }

    /// The sink the input delivers to.
    #[must_use]
    pub fn sink(&self) -> &InputSink {
        &self.sink
    }

    /// The port and the sink, which the backend keeps.
    #[must_use]
    pub fn into_parts(self) -> (&'a Port, InputSink) {
        (self.port, self.sink)
    }
}

/// What [`ClientInterface::open_output`](crate::custom::ClientInterface::open_output) is asked for:
/// the listed port, and the sink that takes what the output could not send.
///
/// `OpenOutput` is `#[non_exhaustive]`.
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenOutput<'a> {
    port: &'a Port,
    sink: OutputSink,
}

impl<'a> OpenOutput<'a> {
    pub(crate) fn new(port: &'a Port, sink: OutputSink) -> Self {
        Self { port, sink }
    }

    /// The port to open.
    #[must_use]
    pub fn port(&self) -> &'a Port {
        self.port
    }

    /// The sink the output reports to.
    #[must_use]
    pub fn sink(&self) -> &OutputSink {
        &self.sink
    }

    /// The port and the sink, which the backend keeps.
    #[must_use]
    pub fn into_parts(self) -> (&'a Port, OutputSink) {
        (self.port, self.sink)
    }
}

/// What [`ClientInterface::publish`](crate::custom::ClientInterface::publish) is asked for: the
/// Endpoint, the proof that the call is on the main thread, and the sinks of the Endpoint's two
/// directions.
///
/// `Publish` is `#[non_exhaustive]`.
#[derive(Debug)]
#[non_exhaustive]
pub struct Publish<'a> {
    main: MainThreadMarker,
    endpoint: &'a Endpoint,
    protocol: Option<Protocol>,
    input: InputSink,
    output: OutputSink,
}

impl<'a> Publish<'a> {
    pub(crate) fn new(
        main: MainThreadMarker,
        endpoint: &'a Endpoint,
        protocol: Option<Protocol>,
        input: InputSink,
        output: OutputSink,
    ) -> Self {
        Self {
            main,
            endpoint,
            protocol,
            input,
            output,
        }
    }

    /// Proof that the call is on the main thread, which macOS needs and every other target takes
    /// for the same shape.
    #[must_use]
    pub fn main(&self) -> MainThreadMarker {
        self.main
    }

    /// The Endpoint to publish.
    #[must_use]
    pub fn endpoint(&self) -> &'a Endpoint {
        self.endpoint
    }

    /// The protocol the Endpoint is in, as its configuration says (`None` for a reserved value). A
    /// MIDI 1.0 Endpoint (`Some(Protocol::Midi1)`) takes packets with a MIDI 1.0 form only.
    #[must_use]
    pub fn protocol(&self) -> Option<Protocol> {
        self.protocol
    }

    /// The sink that takes what other applications write to the Endpoint.
    #[must_use]
    pub fn input(&self) -> &InputSink {
        &self.input
    }

    /// The sink that takes what the Endpoint could not send.
    #[must_use]
    pub fn output(&self) -> &OutputSink {
        &self.output
    }

    /// The two sinks, which the backend keeps.
    #[must_use]
    pub fn into_sinks(self) -> (InputSink, OutputSink) {
        (self.input, self.output)
    }
}

/// The backend's half of a virtual Endpoint it published: the port other applications subscribe
/// to, the Endpoint object that receives and ends it, and the handle that sends.
///
/// The Endpoint object is neither `Send` nor `Sync` (see
/// [`VirtualEndpointInterface`]), so this handle is neither: it is made, used and dropped on the
/// thread that published. Dropping it calls the Endpoint's
/// [`release`](VirtualEndpointInterface::release) if the
/// [`VirtualEndpoint`](crate::VirtualEndpoint) that holds it has not.
#[derive(Debug)]
#[non_exhaustive]
pub struct VirtualEndpointHandle {
    pub(crate) port: PortId,
    pub(crate) endpoint: Box<dyn VirtualEndpointInterface>,
    pub(crate) output: OutputHandle,
}

impl VirtualEndpointHandle {
    /// An Endpoint at `port`, made of `endpoint`, which receives and ends it, and `output`, which
    /// sends. The port is the id other applications subscribe to; it is not in the client's list of
    /// ports.
    #[must_use]
    pub fn new(
        port: PortId,
        endpoint: impl VirtualEndpointInterface,
        output: impl Into<OutputHandle>,
    ) -> Self {
        Self {
            port,
            endpoint: Box::new(endpoint),
            output: output.into(),
        }
    }
}
