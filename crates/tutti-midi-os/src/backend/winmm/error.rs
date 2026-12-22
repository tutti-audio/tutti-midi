//! The binding's errors as this crate's.

use tutti_winmm::{Error as Binding, Operation};

use crate::{Error, PortId};

/// A failed call of winmm as this crate's error: the function named, its code, and the binding's
/// error as the source.
pub(super) fn os_error(error: Binding) -> Error {
    let call = error.operation().map_or("winmm", Operation::name);
    match error {
        Binding::Thread(source) => Error::Thread(std::sync::Arc::new(source)),
        other => Error::from_os_call(call, other.raw_os_error(), other),
    }
}

/// The error of an open: another application holds the port, or the port went away between the
/// listing and the call.
pub(super) fn open_error(error: Binding, handle: PortId) -> Error {
    if error.is_allocated() {
        Error::ResourceBusy
    } else if error.is_bad_device_id() || matches!(error, Binding::PortMoved { .. }) {
        Error::NotFound(handle)
    } else {
        os_error(error)
    }
}

/// The error of closing an input, which waits for the driver to confirm: a wait that reached its
/// bound is a [`Error::TimedOut`] naming what it waited for.
pub(super) fn close_input_error(error: Binding) -> Error {
    match error {
        Binding::HandlerBusy => Error::timed_out("a callback of the input to return"),
        Binding::WorkerBusy => Error::timed_out("the input's worker thread to end"),
        Binding::CloseNotConfirmed => Error::timed_out("the driver to confirm the close"),
        other => os_error(other),
    }
}

#[cfg(test)]
mod tests;
