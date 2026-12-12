//! No byte string panics a decoder or a state machine. A fixed-seed generator draws the
//! payloads: some are arbitrary bytes, and most carry a valid preamble addressed from the
//! peer to the machine, so the bytes reach the body decoders and the transitions behind them.

use std::time::{Duration, Instant};

use tutti_midi_ci::{
    BodyLimit, BufferLimit, CiCategories, CiDevice, CiMessage, Decoded, Initiator, MaxSysexSize,
    Muid, PeCapabilities, PeEncoding, PeInitiator, PeJson, PeReassemblyLimits, PeSettings,
    ProfileInitiator, ResourceResponder, ResourceStore, ResponderSettings, SimultaneousRequests,
    StreamLimit,
};
use tutti_midi_test_support::device_identity_one_byte_manufacturer;

const ROUNDS: usize = 4000;
const OWN: u32 = 0x0100_0001;
const PEER: u32 = 0x0100_0002;

/// A generator of fixed seed: the splitmix64 sequence.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn bytes(&mut self, len: usize, seven_bit: bool) -> Vec<u8> {
        (0..len)
            .map(|_| {
                let b = self.next().to_le_bytes()[0];
                if seven_bit { b & 0x7F } else { b }
            })
            .collect()
    }
}

fn muid(raw: u32) -> [u8; 4] {
    Muid::new(raw).unwrap().to_bytes()
}

/// A payload: arbitrary bytes, or a CI preamble from the peer to us on a drawn Device ID and
/// Sub-ID#2, and seven-bit bytes behind it.
fn payload(rng: &mut Rng) -> Vec<u8> {
    if rng.below(8) == 0 {
        let len = rng.below(48) as usize;
        return rng.bytes(len, false);
    }
    const SUB_IDS: [u8; 24] = [
        0x70, 0x71, 0x72, 0x73, 0x7D, 0x7E, 0x7F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27,
        0x28, 0x29, 0x2F, 0x30, 0x31, 0x34, 0x35, 0x38, 0x3F,
    ];
    let sub_id2 = SUB_IDS[rng.below(SUB_IDS.len() as u64) as usize];
    let device_id = [0, 5, 15, 0x7E, 0x7F, 0x20][rng.below(6) as usize];
    let version = 1 + rng.below(2) as u8;
    let mut bytes = vec![0x7E, device_id, 0x0D, sub_id2, version];
    bytes.extend(muid(PEER));
    bytes.extend(if rng.below(6) == 0 {
        [0x7F; 4]
    } else {
        muid(OWN)
    });
    let len = rng.below(64) as usize;
    bytes.extend(rng.bytes(len, true));
    bytes
}

#[test]
fn decoding_any_bytes_never_panics_and_a_decoded_message_encodes_to_seven_bit_bytes() {
    let mut rng = Rng(0x7E_0D);
    for _ in 0..ROUNDS {
        let bytes = payload(&mut rng);
        if let Decoded::Message(message) = CiMessage::decode(&bytes) {
            assert!(message.encode().iter().all(|&b| b < 0x80));
        }
    }
}

#[test]
fn the_property_exchange_parsers_never_panic_on_any_bytes() {
    let mut rng = Rng(0x00_0E);
    for _ in 0..ROUNDS {
        let len = rng.below(96) as usize;
        let seven_bit = rng.below(2) == 0;
        let bytes = rng.bytes(len, seven_bit);
        let _ = PeJson::try_from(bytes.as_slice());
        for encoding in [
            PeEncoding::Ascii,
            PeEncoding::Mcoded7,
            PeEncoding::ZlibMcoded7,
        ] {
            let _ = tutti_midi_ci::decode_body(encoding, &bytes, BodyLimit::new(1 << 12).unwrap());
        }
    }
    // Deep nesting is refused, not recursed into without bound.
    let deep = vec![b'['; 100_000];
    assert!(PeJson::try_from(deep.as_slice()).is_err());
}

fn reassembly() -> PeReassemblyLimits {
    PeReassemblyLimits {
        streams: StreamLimit::new(4).unwrap(),
        bytes: BufferLimit::new(1 << 16).unwrap(),
    }
}

#[test]
fn the_state_machines_never_panic_on_any_message() {
    let t0 = Instant::now();
    let (mut device, _) = CiDevice::new(
        device_identity_one_byte_manufacturer(),
        CiCategories::PROFILE_CONFIGURATION | CiCategories::PROPERTY_EXCHANGE,
        MaxSysexSize::new(512).unwrap(),
        || 0x0200_0001,
        t0,
    );
    let own = Muid::new(OWN).unwrap();
    let peer = Muid::new(PEER).unwrap();
    let (mut profiles, _) = ProfileInitiator::new(own, peer, t0);
    let settings = PeSettings {
        capabilities: PeCapabilities::new(SimultaneousRequests::new(2).unwrap()),
        peer_max_sysex: MaxSysexSize::new(512).unwrap(),
        reassembly: reassembly(),
        body_limit: BodyLimit::new(1 << 12).unwrap(),
    };
    let (mut exchange, _) = PeInitiator::new(own, peer, settings, t0);
    let mut responder = ResourceResponder::new(
        own,
        ResponderSettings {
            capabilities: PeCapabilities::new(SimultaneousRequests::new(2).unwrap()),
            reassembly: reassembly(),
            body_limit: BodyLimit::new(1 << 12).unwrap(),
        },
    );
    let mut store = ResourceStore::new();
    let mut rng = Rng(0xC1);
    let mut now = t0;
    for _ in 0..ROUNDS {
        now += Duration::from_millis(rng.below(400));
        let decoded = CiMessage::decode(&payload(&mut rng));
        let _ = device.on_message(&decoded, now);
        let _ = profiles.on_message(&decoded, now);
        let _ = exchange.on_message(&decoded, now);
        let _ = responder.on_message(&mut store, &decoded, now);
        if rng.below(4) == 0 {
            let _ = device.on_timeout(now);
            let _ = profiles.on_timeout(now);
            let _ = exchange.on_timeout(now);
            let _ = responder.on_timeout(&mut store, now);
        }
    }
}
