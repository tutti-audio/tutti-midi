//! [`Takes`]: what a port takes. A port's agreed Protocol decides which message types it carries
//! (M2-104 sections 3.2, 3.2.1 and 3.3.1); a port on a MIDI 1.0 byte stream also carries only what
//! has bytes there (section 6.2).

use tutti_ump::Ump;
use tutti_ump::stream::Protocol;

use crate::Error;
use crate::midi1::has_byte_stream_form;

/// Why a packet is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The Protocol the port is in does not use the packet's message type.
    NotInProtocol(Protocol),
    /// The port is a MIDI 1.0 byte stream, and the packet has no bytes on it.
    NoByteStreamForm,
}

impl Refusal {
    /// The error of the packet at `index` of a send.
    pub(crate) fn error(self, index: usize) -> Error {
        match self {
            Self::NotInProtocol(protocol) => Error::NotInProtocol { index, protocol },
            Self::NoByteStreamForm => Error::NoByteStreamForm { index },
        }
    }
}

/// What a port takes: a port in `Some(protocol)` takes the message types that Protocol uses, and
/// one whose wire is a MIDI 1.0 byte stream takes only what has bytes there. A port whose
/// Protocol is not agreed (`None`) is refused nothing by its Protocol.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Takes {
    protocol: Option<Protocol>,
    byte_stream: bool,
}

impl Takes {
    pub(crate) const fn new(protocol: Option<Protocol>, byte_stream: bool) -> Self {
        Self {
            protocol,
            byte_stream,
        }
    }

    /// Why `ump` is not taken, or `None` if it is.
    pub(crate) fn refusal(self, ump: Ump) -> Option<Refusal> {
        if let Some(protocol) = self.protocol
            && !protocol.may_use(ump.message_type())
        {
            return Some(Refusal::NotInProtocol(protocol));
        }
        (self.byte_stream && !has_byte_stream_form(ump)).then_some(Refusal::NoByteStreamForm)
    }

    /// Whether `ump` is not taken.
    pub(crate) fn refuses(self, ump: Ump) -> bool {
        self.refusal(ump).is_some()
    }

    /// The position of the first packet of `packets` that is not taken, and why.
    pub(crate) fn first_refused(self, packets: &[Ump]) -> Option<(usize, Refusal)> {
        packets
            .iter()
            .enumerate()
            .find_map(|(index, ump)| self.refusal(*ump).map(|refusal| (index, refusal)))
    }
}

#[cfg(test)]
mod tests;
