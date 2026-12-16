//! Publishing a virtual UMP Endpoint: a client of this process whose Endpoint port other clients
//! subscribe to and write to.
//!
//! The client is a UMP client in the protocol the Endpoint is in. It records the Endpoint (its
//! protocol, Device Identity, Product Instance Id and Function Blocks) with
//! `snd_seq_create_ump_endpoint`, so an application that lists it reads the protocol it carries
//! instead of taking it for a legacy port. That needs alsa-lib 1.2.13 or newer, which the backend
//! needs as a whole.

use std::sync::Arc;

use tutti_alsa::{Address, Client, PortId};
use tutti_rt_lock::Mutex;

use super::client::Shared;
use super::endpoint_info::to_record;
use super::error::os_error;
use super::input::{Input, ThreadInput};
use super::listing::id_of;
use super::output::Output;
use super::own::client_name;
use super::seq_client::{SeqClient, version_for};
use crate::Error;
use std::sync::mpsc::TrySendError;

use tutti_ump::{Instant, Ump};

use crate::custom::{Context, OutputInterface, Publish, VirtualEndpointHandle};
use crate::one_shot::OneShot;

/// Publishes `request.endpoint` on a new client, which the thread reads for what other clients
/// write to it and the sender writes to.
///
/// # Errors
///
/// [`Error::Os`] for the call of alsa-lib that failed.
pub(super) fn publish(
    shared: &Shared,
    context: &Context,
    request: Publish<'_>,
) -> Result<VirtualEndpointHandle, Error> {
    let Publish {
        endpoint,
        protocol,
        input,
        output,
        ..
    } = request;
    let name = &context.settings().name;
    let client =
        Client::open(&client_name(name, " endpoint"), version_for(protocol)).map_err(os_error)?;
    // Ours before the Endpoint's ports exist, so a listing never offers them back.
    let own = shared.own(client.id());
    // Right after the client opens, before any other port: alsa-lib sets the client's protocol
    // from the Endpoint's, renames the client for it, and makes the Endpoint port (port 0) and a
    // port per Group.
    let (record, groups) = to_record(endpoint);
    client
        .create_ump_endpoint(&record, groups)
        .map_err(os_error)?;
    if endpoint.name().is_none() {
        client.rename(name).map_err(os_error)?;
    }
    let port = PortId::new(0).ok_or(Error::Unsupported("the Endpoint port"))?;
    let queue = client.set_port_timestamping(port).map_err(os_error)?;
    let handle = id_of(Address::new(client.id(), port));
    let descriptors = super::announce::descriptors_of(&client)?;
    let released = Arc::new(OneShot::<()>::default());
    let seq = Arc::new(Mutex::new(SeqClient::new(
        client,
        queue,
        own,
        descriptors,
        Arc::clone(&released),
    )));
    shared.register(ThreadInput::new(Arc::clone(&seq), input));
    Ok(VirtualEndpointHandle::new(
        handle,
        Input::new(shared.clone(), context.clone(), released),
        EndpointOutput(Mutex::new(Some(Arc::new(Output::new(
            seq,
            port,
            context.clone(),
            output,
        ))))),
    ))
}

/// The half of an Endpoint that sends. [`release`](OutputInterface::release) lets go of the
/// sequencer client the output holds, so that closing or dropping the Endpoint removes it even while a
/// clone of its [`Sender`](crate::virtual_endpoint::Sender) is alive; a send after it is closed.
///
/// A call takes a reference to the output under the lock and works on it after the lock is let go, so
/// a `close` that waits for the queue never blocks a `send`.
#[derive(Debug)]
struct EndpointOutput(Mutex<Option<Arc<Output>>>);

impl EndpointOutput {
    fn output(&self) -> Option<Arc<Output>> {
        self.0.lock().clone()
    }
}

impl OutputInterface for EndpointOutput {
    fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        match self.output() {
            Some(output) => output.send(packets),
            None => Err(Error::Closed),
        }
    }

    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        match self.output() {
            Some(output) => output.send_at(at, packets),
            None => Err(TrySendError::Disconnected(())),
        }
    }

    fn scheduled(&self) -> usize {
        self.output().map_or(0, |output| output.scheduled())
    }

    fn close(&self) -> Result<(), Error> {
        match self.output() {
            Some(output) => output.close(),
            None => Ok(()),
        }
    }

    fn release(&self) {
        drop(self.0.lock().take());
    }
}
