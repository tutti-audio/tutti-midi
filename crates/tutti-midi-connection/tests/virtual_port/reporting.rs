//! A backend that reports what arrives at an input from inside `publish` and from inside the close
//! of what it published, on the thread that calls. A system need not wait for either to return.

use std::sync::mpsc::TrySendError;
use std::sync::{Arc, Mutex, PoisonError};

use tutti_midi_connection::tutti_midi_os::custom::{
    ClientInterface, InputHandle, InputSink, OpenInput, OpenOutput, OutputHandle, OutputInterface,
    Publish, VirtualEndpointHandle, VirtualEndpointInterface,
};
use tutti_midi_connection::tutti_midi_os::testing::{TestBackend, TestSystem};
use tutti_midi_connection::tutti_midi_os::tutti_ump::{Instant, Ump};
use tutti_midi_connection::tutti_midi_os::{Arrival, Builder, Error, PortId};

/// The inputs that the client has opened.
#[derive(Clone, Debug, Default)]
struct Inputs(Arc<Mutex<Vec<InputSink>>>);

impl Inputs {
    fn report(&self) {
        let sinks = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for sink in sinks {
            sink.push(Arrival::new(crate::support::note_on(60), sink.now()));
            sink.notify();
        }
    }
}

/// Returns a builder of a client of `system` whose virtual port reports from inside the calls.
pub(crate) fn builder(system: &TestSystem) -> Builder {
    let system = system.clone();
    Builder::new().custom(move |context| {
        Ok(Reporting {
            backend: system.backend(context),
            inputs: Inputs::default(),
        })
    })
}

#[derive(Debug)]
struct Reporting {
    backend: TestBackend,
    inputs: Inputs,
}

impl ClientInterface for Reporting {
    fn open_input(&self, request: OpenInput<'_>) -> Result<InputHandle, Error> {
        let mut inputs = self.inputs.0.lock().unwrap_or_else(PoisonError::into_inner);
        inputs.push(request.sink.clone());
        drop(inputs);
        self.backend.open_input(request)
    }

    fn open_output(&self, request: OpenOutput<'_>) -> Result<OutputHandle, Error> {
        self.backend.open_output(request)
    }

    fn publish(&self, _: Publish<'_>) -> Result<VirtualEndpointHandle, Error> {
        self.inputs.report();
        let endpoint = Reported(self.inputs.clone());
        Ok(VirtualEndpointHandle::new(
            PortId::from(1000),
            endpoint,
            Silent,
        ))
    }

    fn close(&self) -> Result<(), Error> {
        self.inputs
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.backend.close()
    }
}

#[derive(Debug)]
struct Reported(Inputs);

impl VirtualEndpointInterface for Reported {
    fn close(&self) -> Result<(), Error> {
        self.0.report();
        Ok(())
    }
}

/// The output of the virtual port, which takes everything.
#[derive(Debug)]
struct Silent;

impl OutputInterface for Silent {
    fn send(&self, _: &[Ump]) -> Result<(), Error> {
        Ok(())
    }

    fn send_at(&self, _: Instant, _: &[Ump]) -> Result<(), TrySendError<()>> {
        Ok(())
    }

    fn close(&self) -> Result<(), Error> {
        Ok(())
    }
}
