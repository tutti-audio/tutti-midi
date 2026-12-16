//! What a backend is asked to publish, and what it gives back for a virtual Endpoint: [`Publish`] and
//! [`VirtualEndpointHandle`].

use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::discovery::Endpoint;
use tutti_ump::stream::Protocol;

use super::{InputSink, OutputHandle, OutputSink, VirtualEndpointInterface};
use crate::PortId;

/// What [`ClientInterface::publish`](crate::custom::ClientInterface::publish) is asked for: the
/// Endpoint, the proof that the call is on the main thread, and the sinks of the Endpoint's two
/// directions.
///
/// `Publish` is `#[non_exhaustive]`.
#[derive(Debug)]
#[non_exhaustive]
pub struct Publish<'a> {
    /// Proof that the call is on the main thread, which macOS needs and every other target takes
    /// for the same shape.
    pub main: MainThreadMarker,
    /// The Endpoint to publish.
    pub endpoint: &'a Endpoint,
    /// The protocol the Endpoint is in, as its configuration says (`None` for a reserved value). An
    /// Endpoint in a Protocol takes the message types it uses (M2-104 sections 3.2 and 3.3.1).
    pub protocol: Option<Protocol>,
    /// The sink that takes what other applications write to the Endpoint.
    pub input: InputSink,
    /// The sink that takes what the Endpoint could not send.
    pub output: OutputSink,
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
