//! The binding's errors as this crate's.

use tutti_winmm::{Error as Binding, Operation};

use crate::{Error, PortHandle};

/// `MMSYSERR_BADDEVICEID` (`mmsystem.h`): the device id names no device.
const BAD_DEVICE_ID: i32 = 2;
/// `MMSYSERR_ALLOCATED` (`mmsystem.h`): another application holds the port.
const ALLOCATED: i32 = 4;

/// The name of the function `operation` is, as winmm names it.
pub(super) fn call_name(operation: Operation) -> &'static str {
    match operation {
        Operation::MidiInOpen => "midiInOpen",
        Operation::MidiInPrepareHeader => "midiInPrepareHeader",
        Operation::MidiInAddBuffer => "midiInAddBuffer",
        Operation::MidiInStart => "midiInStart",
        Operation::MidiInReset => "midiInReset",
        Operation::MidiInUnprepareHeader => "midiInUnprepareHeader",
        Operation::MidiInClose => "midiInClose",
        Operation::MidiInGetDevCaps => "midiInGetDevCaps",
        Operation::MidiOutOpen => "midiOutOpen",
        Operation::MidiOutShortMsg => "midiOutShortMsg",
        Operation::MidiOutLongMsg => "midiOutLongMsg",
        Operation::MidiOutPrepareHeader => "midiOutPrepareHeader",
        Operation::MidiOutUnprepareHeader => "midiOutUnprepareHeader",
        Operation::MidiOutReset => "midiOutReset",
        Operation::MidiOutClose => "midiOutClose",
        Operation::MidiOutGetDevCaps => "midiOutGetDevCaps",
        Operation::CreateEvent => "CreateEventW",
        Operation::SetEvent => "SetEvent",
        Operation::WaitForSingleObject => "WaitForSingleObject",
        Operation::CreateWaitableTimer => "CreateWaitableTimerExW",
        Operation::SetWaitableTimer => "SetWaitableTimer",
        Operation::WaitForMultipleObjects => "WaitForMultipleObjects",
        // An operation the binding names after this one was written.
        _ => "winmm",
    }
}

/// A failed call of winmm as this crate's error: the function named, its code, and the binding's
/// error as the source.
pub(super) fn os(error: Binding) -> Error {
    let call = error.operation().map_or("winmm", call_name);
    match error {
        Binding::Thread(source) => Error::Thread(std::sync::Arc::new(source)),
        other => Error::os(call, other.raw_os_error(), other),
    }
}

/// The error of an open: another application holds the port, or the port went away between the
/// listing and the call.
pub(super) fn open(error: Binding, handle: PortHandle) -> Error {
    match error {
        Binding::PortMoved { .. } => Error::NotFound(handle),
        Binding::Os {
            code: ALLOCATED, ..
        } => Error::ResourceBusy,
        Binding::Os {
            code: BAD_DEVICE_ID,
            ..
        } => Error::NotFound(handle),
        other => os(other),
    }
}

/// The error of closing an input, which waits for the driver to confirm: a wait that reached its
/// bound is a [`Error::TimedOut`] naming what it waited for.
pub(super) fn close_input(error: Binding) -> Error {
    match error {
        Binding::HandlerBusy => Error::timed_out("a callback of the input to return"),
        Binding::WorkerBusy => Error::timed_out("the input's worker thread to end"),
        Binding::CloseNotConfirmed => Error::timed_out("the driver to confirm the close"),
        other => os(other),
    }
}

#[cfg(test)]
mod tests;
