//! The binding's errors as this crate's.

use tutti_midi_services::{Error as Binding, Operation};

use crate::{Error, Unavailable};

/// The error of the call `operation` that failed with `error`: the service missing or stopped is
/// [`Error::Unavailable`], anything else is [`Error::Os`] naming the member the binding says
/// failed, else `operation`, with its `HRESULT` where the binding has one and the binding's error
/// as the source.
pub(super) fn os_error(operation: Operation, error: Binding) -> Error {
    match &error {
        Binding::ApiMissing { .. } => return Error::Unavailable(Unavailable::ApiMissing),
        Binding::ServiceUnavailable => {
            return Error::Unavailable(Unavailable::ServiceNotRunning);
        }
        _ => {}
    }
    let call = error.operation().unwrap_or(operation).name();
    Error::from_os_call(call, error.raw_os_error(), error)
}

#[cfg(test)]
mod tests;
