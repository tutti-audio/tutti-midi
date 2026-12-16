//! Publishing a virtual UMP Endpoint: `MIDIUMPMutableEndpoint` (macOS 15), through the binding's
//! `VirtualEndpoint`.
//!
//! Every call runs on the main thread, as Apple documents the class, and the object stays there: the
//! backend's [`VirtualEndpointInterface`] is not `Send`. What crosses threads is the half that
//! sends, over the binding's `UmpSender`, and the callback that delivers what other applications
//! write, which runs on Core MIDI's thread into the request's `Send` sink.
//!
//! Core MIDI refuses a call with `kMIDINotPermitted` (-10844) for a few milliseconds while other
//! processes create endpoints and accepts it later. Each step is repeated while it is refused, for at
//! most [`Settings::publish_timeout`](crate::custom::Settings::publish_timeout), and then fails with
//! [`Error::TimedOut`]; `publish` blocks that long, on the main thread.

use std::cell::RefCell;
use std::sync::mpsc::TrySendError;
use std::time::Duration;

use tutti_core_midi::{
    FunctionBlock, HostTime, Message, Timebase, UmpSender, VirtualEndpoint as Endpoint, endpoints,
};
use tutti_rt_lock::Mutex;
use tutti_ump::function_block::{self, Info};
use tutti_ump::midi1::U7;
use tutti_ump::midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
use tutti_ump::midi1::sysex::ManufacturerId;
use tutti_ump::tutti_units::Losses;
use tutti_ump::{Instant, Ump};
use web_time::Instant as Clock;

use super::client::os_error;
use super::input::{arrive, pairing};
use super::listing::port_id;
use super::output::wait_for_schedule;
use crate::Error;
use crate::custom::{
    Context, InputSink, OutputInterface, OutputSink, Publish, VirtualEndpointHandle,
    VirtualEndpointInterface,
};
use crate::pairing::{Arrivals, Pairing};
use crate::scheduled::Scheduled;

/// `kMIDINotPermitted` (`MIDIServices.h`).
const NOT_PERMITTED: i32 = -10844;

/// How long a refused step waits before it is tried again.
const RETRY_PAUSE: Duration = Duration::from_millis(10);

/// Publishes `request.endpoint()`, and blocks while Core MIDI refuses a step.
///
/// # Errors
///
/// [`Error::Unsupported`] before macOS 15, [`Error::TimedOut`] if a step is still refused at the
/// publish timeout, [`Error::NotReady`] without the process's client, and [`Error::Os`] for the call
/// of Core MIDI that failed.
pub(super) fn publish(
    context: &Context,
    request: Publish<'_>,
) -> Result<VirtualEndpointHandle, Error> {
    let endpoint = request.endpoint();
    let main = request.main();
    let Some(protocol) = request.protocol() else {
        return Err(Error::Unsupported("an Endpoint in a reserved protocol"));
    };
    let (input, output) = request.into_sinks();
    let client = super::process::client().ok_or(Error::NotReady)?;
    let timebase = Timebase::get().map_err(os_error)?;
    let bound = context.settings().publish_timeout;
    let name = endpoint.name().map_or_else(
        || context.settings().name.clone(),
        |name| name.as_str().to_owned(),
    );
    let identity = endpoint.identity().copied().unwrap_or_else(unidentified);
    let blocks = blocks_of(endpoint);
    let blocks: Vec<(Info, Option<&str>)> = blocks
        .iter()
        .map(|(info, name)| (*info, name.as_deref()))
        .collect();

    // No listing while the Endpoint is made: its ports are the client's own.
    let publishing = super::process::PUBLISHING.lock();
    let created = retry(bound, "Core MIDI to create the Endpoint", || {
        let mut builder = Endpoint::builder(main, client, &name, &identity).protocol(protocol);
        if let Some(instance) = endpoint.product_instance_id() {
            builder = builder.instance(instance);
        }
        let (sink, mut arrivals) = (input.clone(), Arrivals::default());
        builder.create(move |message: Message| {
            let pairing = pairing(&sink, timebase);
            arrive(&sink, &mut arrivals, timebase, &pairing, message);
        })
    })?;
    let handles = if blocks.is_empty() {
        Vec::new()
    } else {
        retry(bound, "Core MIDI to register the Function Blocks", || {
            created.register_function_blocks(&blocks, endpoint.static_function_blocks())
        })?
    };
    retry(bound, "Core MIDI to enable the Endpoint", || {
        created.set_enabled(true)
    })?;
    let sender = retry(bound, "Core MIDI to give the Endpoint's source", || {
        created.sender()
    })?;
    // The ids are the Endpoint's own, read from its source and destination, not found in a listing.
    let source = retry(bound, "Core MIDI to give the Endpoint's source", || {
        created.source()
    })?;
    let destination = retry(
        bound,
        "Core MIDI to give the Endpoint's destination",
        || created.destination(),
    )?;
    let ids = vec![source.id().get(), destination.id().get()];
    // Everything that can fail has: nothing is added before this.
    super::process::own(&ids);
    drop(publishing);

    let port = port_id(source.id());
    let handle = CoreMidiEndpoint {
        endpoint: RefCell::new(Some(created)),
        _blocks: handles,
        context: context.clone(),
        sender: sender.clone(),
        ids,
        input,
    };
    let output_half = EndpointOutput {
        sender,
        timebase,
        scheduled: Mutex::new(Scheduled::default()),
        context: context.clone(),
        sink: output,
    };
    Ok(VirtualEndpointHandle::new(port, handle, output_half))
}

/// What the Endpoint is identified as when the application gave no Device Identity: the MIDI 2.0
/// non-commercial manufacturer id, which M2-101 Appendix D gives for UMP Endpoint Discovery, with no
/// family, member or revision.
fn unidentified() -> IdentityReply {
    let zero = U7::new(0).expect("0 is a 7-bit value");
    IdentityReply {
        manufacturer: ManufacturerId::MIDI2_NON_COMMERCIAL,
        family_code: [zero; 2],
        family_member_code: [zero; 2],
        software_revision_level: SoftwareRevisionLevel::from([zero; 4]),
    }
}

/// The Function Blocks of `endpoint`, each as the Function Block Info the system takes and its name.
fn blocks_of(endpoint: &tutti_ump::discovery::Endpoint) -> Vec<(Info, Option<String>)> {
    endpoint
        .blocks()
        .iter()
        .zip(0..)
        .filter_map(|(block, number)| {
            let number = function_block::Number::new(number)?;
            let name = block.name().as_str();
            Some((
                Info::from((number, block)),
                (!name.is_empty()).then(|| name.to_owned()),
            ))
        })
        .collect()
}

/// Calls `call` again while Core MIDI refuses it with `kMIDINotPermitted`, for at most `bound`.
fn retry<T>(
    bound: Duration,
    waiting_for: &'static str,
    mut call: impl FnMut() -> Result<T, tutti_core_midi::Error>,
) -> Result<T, Error> {
    let started = Clock::now();
    loop {
        match call() {
            Ok(value) => return Ok(value),
            Err(tutti_core_midi::Error::UmpEndpointUnsupported) => {
                return Err(Error::Unsupported(
                    "Core MIDI has no UMP Endpoint before macOS 15",
                ));
            }
            Err(error) if error.raw_os_error() == Some(NOT_PERMITTED) => {
                if started.elapsed() >= bound {
                    return Err(Error::timed_out(waiting_for));
                }
                std::thread::sleep(RETRY_PAUSE);
            }
            Err(error) => return Err(os_error(error)),
        }
    }
}

/// The Endpoint object: it stays on the main thread, and ends there.
#[derive(Debug)]
struct CoreMidiEndpoint {
    endpoint: RefCell<Option<Endpoint>>,
    /// The Function Blocks' handles, which belong to the main thread too.
    _blocks: Vec<FunctionBlock>,
    context: Context,
    sender: UmpSender,
    /// The ids of its source and destination, which the client does not list.
    ids: Vec<i32>,
    input: InputSink,
}

impl CoreMidiEndpoint {
    /// Reports the losses of what other applications wrote, and removes the Endpoint from the
    /// system. Returns whether it was there.
    fn end(&self) -> bool {
        let lost = self.sender.losses().lost;
        if lost > 0 {
            self.input.lose(Losses::lost(lost));
        }
        if self.sender.panicked() {
            self.input.fail(Error::Panicked);
        }
        self.endpoint.borrow_mut().take().is_some()
    }
}

impl VirtualEndpointInterface for CoreMidiEndpoint {
    /// Removes the Endpoint and waits until Core MIDI no longer lists it, for at most the close
    /// timeout.
    fn close(&self) -> Result<(), Error> {
        self.end();
        let bound = self.context.settings().close_timeout;
        let started = Clock::now();
        while endpoints().is_ok_and(|infos| {
            infos.iter().any(|info| {
                info.source_unique_id
                    .is_some_and(|id| self.ids.contains(&id.get()))
            })
        }) {
            if started.elapsed() >= bound {
                return Err(Error::timed_out("Core MIDI to remove the Endpoint"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    fn release(&self) {
        self.end();
    }
}

/// The half of the Endpoint that sends: the binding's `UmpSender`, which any thread may use. A send
/// after the Endpoint is gone is closed.
#[derive(Debug)]
struct EndpointOutput {
    sender: UmpSender,
    timebase: Timebase,
    scheduled: Mutex<Scheduled>,
    context: Context,
    sink: OutputSink,
}

impl EndpointOutput {
    /// The host time of the client's instant `at`, by a pairing of the two clocks read now.
    fn host_time(&self, at: Instant) -> HostTime {
        let before = self.context.now();
        let os = self.timebase.duration(HostTime::now());
        let pairing = Pairing::midpoint(before, self.context.now(), os);
        self.timebase.host_time(pairing.departure(at))
    }
}

impl OutputInterface for EndpointOutput {
    /// Sends each packet now, one call of Core MIDI each. The packets after a refused one are counted
    /// lost.
    fn send(&self, packets: &[Ump]) -> Result<(), Error> {
        for (sent, packet) in packets.iter().enumerate() {
            if let Err(error) = self.sender.send_at(HostTime::now(), packet) {
                self.sink.lose(Losses::lost((packets.len() - sent) as u64));
                return Err(match error {
                    tutti_core_midi::Error::EndpointGone => Error::Closed,
                    other => os_error(other),
                });
            }
        }
        Ok(())
    }

    /// Hands each packet to Core MIDI for `at`, which holds it until then, in a call of its own: there
    /// is no list to fill, so this never answers `Full`. The packets handed over are noted before an
    /// error returns, so `close` waits for them, and the packets after the one that failed are counted
    /// lost.
    fn send_at(&self, at: Instant, packets: &[Ump]) -> Result<(), TrySendError<()>> {
        let host = self.host_time(at);
        let now = self.context.now();
        let mut scheduled = 0;
        let mut failure = None;
        for packet in packets {
            match self.sender.send_at(host, packet) {
                Ok(()) => scheduled += 1,
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        if scheduled > 0 {
            self.scheduled.lock().add(at, scheduled, now);
        }
        match failure {
            None => Ok(()),
            Some(error) => {
                self.sink
                    .lose(Losses::lost((packets.len() - scheduled) as u64));
                if error != tutti_core_midi::Error::EndpointGone {
                    self.sink.fail(os_error(error));
                }
                Err(TrySendError::Disconnected(()))
            }
        }
    }

    /// Core MIDI holds the scheduled packets, not this crate.
    fn scheduled(&self) -> usize {
        0
    }

    /// Waits until the time of the latest scheduled packet, at most the close timeout. Core MIDI gives
    /// a source no way to take scheduled packets back, so at the bound they are counted lost and may
    /// still be delivered.
    fn close(&self) -> Result<(), Error> {
        wait_for_schedule(&self.scheduled, &self.context, &self.sink, || {})
    }
}
