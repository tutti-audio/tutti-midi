//! Publishing a virtual UMP Endpoint: a client of this process whose Endpoint port other clients
//! subscribe to and write to.
//!
//! The client is a UMP client in the protocol the Endpoint is in. It records the Endpoint (its
//! protocol, Device Identity, Product Instance Id and Function Blocks) with
//! `snd_seq_create_ump_endpoint`, so an application that lists it reads the protocol it carries
//! instead of taking it for a legacy port. That needs alsa-lib 1.2.13 or newer
//! (`cfg(alsa_ump_create)`); below it the call is refused by name.

use std::os::fd::OwnedFd;
use std::sync::Arc;

use tutti_rt_lock::Mutex;
use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::discovery::Endpoint;

use super::input::{Input, ThreadInput};
use super::output::Output;
use super::seq_client::{Latch, SeqClient};
use crate::core::Core;
use crate::input_state::InputState;
use crate::output_state::OutputState;
use crate::{Error, PortHandle};
use tutti_alsa::PortId;
use tutti_ump::stream::Protocol;

/// A client that has made its Endpoint, before the thread reads it.
#[derive(Debug)]
pub(crate) struct EndpointClient {
    seq: Arc<Mutex<SeqClient>>,
    latch: Arc<Latch>,
    descriptors: Vec<OwnedFd>,
    port: PortId,
    handle: PortHandle,
    protocol: Protocol,
}

impl EndpointClient {
    /// The Endpoint's port, which other applications list and subscribe to.
    pub(crate) fn handle(&self) -> PortHandle {
        self.handle
    }

    /// The protocol the Endpoint is in.
    pub(crate) fn protocol(&self) -> Protocol {
        self.protocol
    }

    /// Hands the client to the thread, which reads what other applications write to it, and
    /// returns the sending half and the releasing half.
    pub(crate) fn start(
        self,
        core: &Arc<Core>,
        input: &Arc<InputState>,
        output: &Arc<OutputState>,
    ) -> (Output, Input) {
        core.platform.register(ThreadInput::new(
            Arc::clone(&self.seq),
            self.descriptors,
            Arc::clone(input),
        ));
        (
            Output::new(self.seq, self.port, Arc::clone(core), Arc::clone(output)),
            Input::new(Arc::clone(core), Arc::clone(&input.status), self.latch),
        )
    }
}

/// Publishes `endpoint` on a new client.
///
/// # Errors
///
/// [`Error::Unsupported`] below alsa-lib 1.2.13, and [`Error::Os`] for the call of alsa-lib that
/// failed.
#[cfg(alsa_ump_create)]
pub(crate) fn publish(
    core: &Arc<Core>,
    _main: MainThreadMarker,
    endpoint: &Endpoint,
) -> Result<EndpointClient, Error> {
    use tutti_alsa::{Address, Client};
    use tutti_ump::reserved::MaybeReserved;

    use super::endpoint_info::to_record;
    use super::os_error;
    use super::own::client_name;
    use super::ports::handle_of;
    use super::seq_client::version_for;

    let protocol = match endpoint.configuration().protocol {
        MaybeReserved::Value(Protocol::Midi2) => Protocol::Midi2,
        _ => Protocol::Midi1,
    };
    let client = Client::open(
        &client_name(&core.settings.name, " endpoint"),
        version_for(protocol),
    )
    .map_err(os_error)?;
    // Ours before the Endpoint's ports exist, so a listing never offers them back.
    let own = core.platform.own(client.id());
    // Right after the client opens, before any other port: alsa-lib sets the client's protocol
    // from the Endpoint's, renames the client for it, and makes the Endpoint port (port 0) and a
    // port per Group.
    let (record, groups) = to_record(endpoint);
    client
        .create_ump_endpoint(&record, groups)
        .map_err(os_error)?;
    if endpoint.name().is_none() {
        client.rename(&core.settings.name).map_err(os_error)?;
    }
    let port = PortId::new(0).ok_or(Error::Unsupported("the Endpoint port"))?;
    let queue = client.set_port_timestamping(port).map_err(os_error)?;
    let handle = handle_of(Address::new(client.id(), port));
    let descriptors = super::watch::descriptors_of(&client)?;
    let latch = Arc::new(Latch::default());
    Ok(EndpointClient {
        seq: Arc::new(Mutex::new(SeqClient::new(
            client,
            queue,
            own,
            Arc::clone(&latch),
        ))),
        latch,
        descriptors,
        port,
        handle,
        protocol,
    })
}

/// Refuses: below alsa-lib 1.2.13 there is no call to record a UMP Endpoint for the client, and a
/// port published without its record would be read as a legacy port.
///
/// # Errors
///
/// Always [`Error::Unsupported`].
#[cfg(not(alsa_ump_create))]
pub(crate) fn publish(
    _core: &Arc<Core>,
    _main: MainThreadMarker,
    _endpoint: &Endpoint,
) -> Result<EndpointClient, Error> {
    Err(Error::Unsupported("alsa-lib older than 1.2.13"))
}
