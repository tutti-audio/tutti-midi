//! What a backend is asked to publish, and what it gives back for a virtual Endpoint: [`Publish`]
//! and [`VirtualEndpointHandle`].

use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::discovery::Endpoint;

use super::{InputSink, OutputHandle, OutputSink, VirtualEndpointInterface};
use crate::PortId;

/// The virtual Endpoint to publish, and where its traffic goes.
///
/// It is the argument of [`ClientInterface::publish`](crate::custom::ClientInterface::publish), and
/// is `#[non_exhaustive]`.
#[derive(Debug)]
#[non_exhaustive]
pub struct Publish<'a> {
    /// Proof that the call is on the main thread.
    ///
    /// macOS needs this; other targets take it so the signature is the same.
    pub main: MainThreadMarker,
    /// The Endpoint to publish. It declares a Device Identity.
    ///
    /// In its [`protocol`](Endpoint::protocol) it takes the message types that protocol uses
    /// (M2-104 sections 3.2 and 3.3.1).
    pub endpoint: &'a Endpoint,
    /// Where to deliver what other applications write to the Endpoint.
    pub input: InputSink,
    /// Where to report what the Endpoint could not send.
    pub output: OutputSink,
}

impl<'a> Publish<'a> {
    pub(crate) fn new(
        main: MainThreadMarker,
        endpoint: &'a Endpoint,
        input: InputSink,
        output: OutputSink,
    ) -> Self {
        Self {
            main,
            endpoint,
            input,
            output,
        }
    }
}

/// What your backend returns for a virtual Endpoint it published.
///
/// It has the id other applications connect to, the object that receives and ends the Endpoint,
/// and the handle that sends.
///
/// The handle is neither `Send` nor `Sync`, because the Endpoint object is not. It is made, used
/// and dropped on the thread that published. Dropping it calls the Endpoint's
/// [`release`](VirtualEndpointInterface::release), if the
/// [`VirtualEndpoint`](crate::VirtualEndpoint) has not.
#[derive(Debug)]
#[non_exhaustive]
pub struct VirtualEndpointHandle {
    pub(crate) port: PortId,
    pub(crate) endpoint: Box<dyn VirtualEndpointInterface>,
    pub(crate) output: OutputHandle,
}

impl VirtualEndpointHandle {
    /// Creates the handle of an Endpoint.
    ///
    /// `port` is the id other applications connect to; the client does not list it. `endpoint`
    /// receives and ends it, and `output` sends.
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
