//! What the Windows MIDI Services suites share: the peer, another application's session.

use std::sync::mpsc;

use tutti_midi_os::tutti_ump::Ump;
use tutti_midi_services::{Connection, Message, Session};

use crate::support::HANG_GUARD;

/// The id of the endpoint a port is, which the service names it by.
pub(crate) fn endpoint_id(port: &tutti_midi_os::Port) -> String {
    match &port.identity {
        tutti_midi_os::OsPortIdentity::MidiServices(id) => id.clone(),
        other => panic!("a Windows MIDI Services port: {other:?}"),
    }
}

/// Another application: a session of the service, with a connection that sends to one endpoint and
/// one that receives from another.
pub(crate) struct Peer {
    session: Session,
}

impl Peer {
    pub(crate) fn open(name: &str) -> Self {
        let session = Session::create(name).expect("a session");
        Self { session }
    }

    /// A connection that sends to the endpoint `id`.
    pub(crate) fn sender(&self, id: &str) -> Connection {
        self.session
            .connect_send_only(id)
            .expect("a connection to send on")
    }

    /// A connection that receives what arrives at the endpoint `id`, and what it receives.
    pub(crate) fn receiver(&self, id: &str) -> (Connection, Received) {
        let (tx, rx) = mpsc::channel();
        let connection = self
            .session
            .connect(id, move |message| {
                // The test may have ended: a send to a dropped receiver is the end. A message that
                // cannot be read is no message, and the test then waits in vain for it.
                if let Ok(Message { ump, .. }) = message {
                    let _ = tx.send(ump);
                }
            })
            .expect("a connection to receive on");
        (connection, Received(rx))
    }
}

/// What the peer's connection received.
pub(crate) struct Received(mpsc::Receiver<Ump>);

impl Received {
    /// The next packet, waiting for it.
    pub(crate) fn next(&self) -> Ump {
        self.0
            .recv_timeout(HANG_GUARD)
            .expect("the packet arrives at the peer")
    }

    /// The packet that is there now, if any.
    pub(crate) fn try_next(&self) -> Option<Ump> {
        self.0.try_recv().ok()
    }
}
