//! What a backend is asked to open: [`OpenInput`] and [`OpenOutput`].

use super::{InputSink, OutputSink};
use crate::Port;

/// What [`ClientInterface::open_input`](crate::custom::ClientInterface::open_input) is asked for:
/// the listed port, and the sink that takes what it sends.
///
/// `OpenInput` is `#[non_exhaustive]`: a later version of the crate may add what an open is told.
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenInput<'a> {
    /// The port to open.
    pub port: &'a Port,
    /// The sink the input delivers to.
    pub sink: InputSink,
}

impl<'a> OpenInput<'a> {
    pub(crate) fn new(port: &'a Port, sink: InputSink) -> Self {
        Self { port, sink }
    }
}

/// What [`ClientInterface::open_output`](crate::custom::ClientInterface::open_output) is asked for:
/// the listed port, and the sink that takes what the output could not send.
///
/// `OpenOutput` is `#[non_exhaustive]`.
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenOutput<'a> {
    /// The port to open.
    pub port: &'a Port,
    /// The sink the output reports to.
    pub sink: OutputSink,
}

impl<'a> OpenOutput<'a> {
    pub(crate) fn new(port: &'a Port, sink: OutputSink) -> Self {
        Self { port, sink }
    }
}
