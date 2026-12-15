//! The binding's errors as this crate's.

use tutti_midi_services::{Error as Binding, Operation};

use crate::{Error, Unavailable};

/// The error of the call `operation` that failed with `error`: the service missing or stopped is
/// [`Error::Unavailable`], anything else is [`Error::Os`] naming the member the binding says failed,
/// else `operation`, with its `HRESULT` where the binding has one and the binding's error as the
/// source.
pub(super) fn map(operation: Operation, error: Binding) -> Error {
    let call = match &error {
        Binding::ApiMissing { .. } => return Error::Unavailable(Unavailable::ApiMissing),
        Binding::ServiceUnavailable => {
            return Error::Unavailable(Unavailable::ServiceNotRunning);
        }
        Binding::Os { operation, .. }
        | Binding::Refused { operation }
        | Binding::OsValue { operation, .. } => operation.name(),
        _ => operation.name(),
    };
    Error::os(call, error.raw_os_error(), error)
}

#[cfg(test)]
mod tests;
