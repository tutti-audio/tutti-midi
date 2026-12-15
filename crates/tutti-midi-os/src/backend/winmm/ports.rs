//! The list of ports, from winmm's two lists.

use std::collections::BTreeMap;

use tutti_winmm::{Input, InputPort, Output, OutputPort, Port as Bound, ports};

use super::listing::{self, PortHandles};
use crate::Port;
use crate::{PortDirection, PortHandle, WinMmPort};

/// A port of winmm's, as `open` takes it.
#[derive(Clone, Debug)]
pub(super) enum DriverPort {
    Input(InputPort),
    Output(OutputPort),
}

/// The handles minted so far, and the ports the last look found as the binding opens them.
#[derive(Debug)]
pub(super) struct Lister {
    handles: PortHandles,
    kept: BTreeMap<PortHandle, DriverPort>,
}

/// What names `port`'s device: the interface path the driver gives, else its name and ids.
fn device<D: tutti_winmm::Direction>(port: &Bound<D>) -> WinMmPort {
    match port.interface() {
        Some(path) => WinMmPort::Interface(path.to_owned()),
        None => {
            let caps = port.caps();
            WinMmPort::Named {
                name: caps.name.clone(),
                manufacturer: caps.manufacturer,
                product: caps.product,
            }
        }
    }
}

fn described<D: tutti_winmm::Direction>(port: &Bound<D>) -> listing::Reported {
    listing::Reported {
        device: device(port),
        name: port.name().to_owned(),
        driver_name: port.caps().name.clone(),
    }
}

impl Lister {
    pub(super) fn new() -> Self {
        Self {
            handles: PortHandles::new(),
            kept: BTreeMap::new(),
        }
    }

    /// Asks winmm for its ports, keeps them as the binding opens them, and returns them as this
    /// crate lists them: inputs, then outputs.
    pub(super) fn look(&mut self) -> Vec<Port> {
        let inputs = ports::<Input>();
        let outputs = ports::<Output>();
        let described_inputs: Vec<_> = inputs.iter().map(described).collect();
        let described_outputs: Vec<_> = outputs.iter().map(described).collect();
        let mut present =
            listing::ports(PortDirection::Input, &mut self.handles, &described_inputs);
        let listed_outputs =
            listing::ports(PortDirection::Output, &mut self.handles, &described_outputs);
        self.kept = present
            .iter()
            .zip(inputs)
            .map(|(port, binding)| (port.handle, DriverPort::Input(binding)))
            .chain(
                listed_outputs
                    .iter()
                    .zip(outputs)
                    .map(|(port, binding)| (port.handle, DriverPort::Output(binding))),
            )
            .collect();
        present.extend(listed_outputs);
        present
    }

    /// The input port `handle` is, as the binding opens it.
    pub(super) fn input(&self, handle: PortHandle) -> Option<InputPort> {
        match self.kept.get(&handle)? {
            DriverPort::Input(port) => Some(port.clone()),
            DriverPort::Output(_) => None,
        }
    }

    /// The output port `handle` is, as the binding opens it.
    pub(super) fn output(&self, handle: PortHandle) -> Option<OutputPort> {
        match self.kept.get(&handle)? {
            DriverPort::Output(port) => Some(port.clone()),
            DriverPort::Input(_) => None,
        }
    }
}
