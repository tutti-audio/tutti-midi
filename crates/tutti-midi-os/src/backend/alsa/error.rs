//! The errors of alsa-lib as this crate's.

use tutti_alsa::Error as AlsaError;

use crate::{Error, PortId};

/// A failed call of alsa-lib as this crate's error: the call named, its code, and the binding's
/// error as the source.
pub(super) fn os_error(error: AlsaError) -> Error {
    let call = match &error {
        AlsaError::Call { operation, .. } => operation.name(),
        _ => "ALSA",
    };
    let code = error.raw_os_error();
    Error::from_os_call(call, code, error)
}

/// The error of a subscription alsa-lib refused: another client holds the port, or the port went
/// away between the listing and the call.
pub(super) fn subscription_error(error: AlsaError, handle: PortId) -> Error {
    if error.is_busy() {
        Error::ResourceBusy
    } else if error.is_no_such_address() {
        Error::NotFound(handle)
    } else {
        os_error(error)
    }
}

#[cfg(test)]
mod tests;
