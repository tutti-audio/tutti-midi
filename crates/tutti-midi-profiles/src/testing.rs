//! Fixtures the unit tests share.

use tutti_midi_ci::{
    CiAction, CiDeviceId, CiHeader, CiMessage, Decoded, Initiator, Muid, ProfileAction,
    ProfileChannels, ProfileFormat, ProfileId, ProfileInitiator, ProfileTable, ProfileTarget,
};
use tutti_ump::MidiChannel;

/// The source of the messages a test decodes.
pub(super) const SRC: u32 = 0x0123_4567;
/// The destination of the messages a test decodes.
pub(super) const DST: u32 = 0x0007_7777;
/// The device under test, in a test with a peer.
pub(super) const OURS: u32 = 0x0100_0001;
/// The peer of the device under test.
pub(super) const PEER: u32 = 0x0200_0002;

/// The target at `address` that names `channels`; a Group or Function Block
/// names none (§7.8 note).
pub(super) fn target_at(address: CiDeviceId, channels: u16) -> ProfileTarget {
    match address {
        CiDeviceId::Channel(channel) => ProfileTarget::Channel {
            channel,
            channels: ProfileChannels::new(channels).unwrap(),
        },
        CiDeviceId::Group => ProfileTarget::Group,
        CiDeviceId::FunctionBlock => ProfileTarget::FunctionBlock,
    }
}

/// A header from `source`, on `address`.
pub(super) fn header_from(source: u32, address: CiDeviceId) -> CiHeader {
    CiHeader {
        device_id: address,
        ..CiHeader::new(Muid::new(source).unwrap())
    }
}

/// A header from [`SRC`], on `address`.
pub(super) fn header_on(address: CiDeviceId) -> CiHeader {
    header_from(SRC, address)
}

/// The Destination bytes of [`DST`].
pub(super) fn to_dst() -> [u8; 4] {
    Muid::new(DST).unwrap().to_le7()
}

/// `7E <id> 0D <sub> 02 src dst`, the preamble of a Version 2 message from
/// [`SRC`].
pub(super) fn preamble(device_id: u8, sub: u8, destination: [u8; 4]) -> Vec<u8> {
    let mut bytes = vec![0x7E, device_id, 0x0D, sub, 0x02];
    bytes.extend(Muid::new(SRC).unwrap().to_le7());
    bytes.extend(destination);
    bytes
}

/// The Channel `n`.
pub(super) fn channel(n: u8) -> CiDeviceId {
    CiDeviceId::Channel(MidiChannel::new(n).unwrap())
}

/// An action that may carry a message to send.
pub(super) trait Action {
    fn message(&self) -> Option<&CiMessage>;
}

impl Action for CiAction {
    fn message(&self) -> Option<&CiMessage> {
        match self {
            Self::Send(message) => Some(message),
            _ => None,
        }
    }
}

impl Action for ProfileAction {
    fn message(&self) -> Option<&CiMessage> {
        match self {
            Self::Send(message) => Some(message),
            _ => None,
        }
    }
}

/// The messages among `actions`, in order.
pub(super) fn sent<A: Action>(actions: &[A]) -> Vec<&CiMessage> {
    actions.iter().filter_map(Action::message).collect()
}

/// The table of a fresh Initiator after `profile` is reported enabled or
/// disabled at `address` by the peer, on one channel.
pub(super) fn profile_table(
    address: CiDeviceId,
    profile: ProfileId,
    enabled: bool,
) -> ProfileTable {
    let (mut peer, _) = ProfileInitiator::new(
        Muid::new(OURS).unwrap(),
        Muid::new(PEER).unwrap(),
        web_time::Instant::now(),
    );
    let header = header_from(PEER, address);
    let target = target_at(address, 1);
    peer.on_message(
        &Decoded::Message(if enabled {
            CiMessage::ProfileEnabled {
                source: header.source,
                format: ProfileFormat::current(target),
                profile,
            }
        } else {
            CiMessage::ProfileDisabled {
                source: header.source,
                format: ProfileFormat::current(target),
                profile,
            }
        }),
        web_time::Instant::now(),
    );
    peer.table().clone()
}

/// The message `bytes` decode to.
pub(super) fn decoded(bytes: &[u8]) -> CiMessage {
    match CiMessage::decode(bytes) {
        Decoded::Message(message) => message,
        other => panic!("expected a message, got {other:?}"),
    }
}
