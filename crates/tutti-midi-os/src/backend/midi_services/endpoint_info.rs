//! What the service reports of an endpoint: its report, its protocols and the protocol it is in.

use tutti_midi_services::{self as binding, Endpoint};
use tutti_ump::discovery::{EndpointReport, Protocols};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;

/// The report the binding read of an endpoint, under its name where the service has one. The
/// Group Terminal Blocks and whether discovery completed are not carried: an endpoint whose
/// discovery has not completed is reported again when it does.
pub(super) fn report_of(name: &str, info: binding::EndpointInfo) -> EndpointReport {
    EndpointReport {
        name: Some(name.to_owned()).filter(|name| !name.is_empty()),
        ..info.report
    }
}

/// The protocols a port of `endpoint` supports, as the service reports them; `None` where its info
/// could not be read or names none.
pub(super) fn protocols_of(endpoint: &Endpoint) -> Option<Protocols> {
    endpoint
        .info
        .as_ref()
        .ok()
        .and_then(|info| info.report.protocols)
}

/// The protocol a port of `endpoint` is in, as the service reports it: the one agreed by MIDI 2.0
/// protocol negotiation, `None` until then (and where the info could not be read). The
/// specification gives no default, so none is made up.
pub(super) fn protocol_of(endpoint: &Endpoint) -> Option<Protocol> {
    endpoint
        .info
        .as_ref()
        .ok()
        .and_then(|info| info.report.protocol)
        .and_then(MaybeReserved::value)
}

#[cfg(test)]
mod tests;
