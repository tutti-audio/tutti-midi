//! What a backend is asked to open: [`OpenInput`] and [`OpenOutput`].

use super::{InputSink, OutputSink};
use crate::Port;

/// The port to open for input, and where to deliver what it sends.
///
/// It is the argument of
/// [`ClientInterface::open_input`](crate::custom::ClientInterface::open_input). It is
/// `#[non_exhaustive]`, so a field can be added without breaking your backend.
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenInput<'a> {
    /// The port to open.
    pub port: &'a Port,
    /// Where to deliver what arrives.
    pub sink: InputSink,
}

impl<'a> OpenInput<'a> {
    pub(crate) fn new(port: &'a Port, sink: InputSink) -> Self {
        Self { port, sink }
    }
}

/// The port to open for output, and where to report what could not be sent.
///
/// It is the argument of
/// [`ClientInterface::open_output`](crate::custom::ClientInterface::open_output).
#[derive(Debug)]
#[non_exhaustive]
pub struct OpenOutput<'a> {
    /// The port to open.
    pub port: &'a Port,
    /// Where to report what could not be sent.
    pub sink: OutputSink,
}

impl<'a> OpenOutput<'a> {
    pub(crate) fn new(port: &'a Port, sink: OutputSink) -> Self {
        Self { port, sink }
    }
}
