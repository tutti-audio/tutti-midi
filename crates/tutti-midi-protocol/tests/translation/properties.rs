//! Properties of the two translators over arbitrary packets, with a fixed seed.

use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use tutti_midi_protocol::{Midi1Translator, Midi2Translator};
use tutti_ump::midi1::parse_exact;
use tutti_ump::{Message, MidiGroup, Ump};

fn config() -> Config {
    Config {
        cases: 512,
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(0x4d49_4449_0002),
        ..Config::default()
    }
}

/// A packet of any bits, or a channel voice packet of either protocol with the status, the
/// controller and the data the translations treat specially.
fn packet() -> impl Strategy<Value = Ump> {
    let controller = prop::sample::select(vec![
        0u32, 6, 32, 38, 88, 96, 97, 98, 99, 100, 101, 120, 121, 123, 7, 74,
    ]);
    let voice = (
        prop::sample::select(vec![0x2u32, 0x4]),
        0u32..16,
        prop::sample::select(vec![0x8u32, 0x9, 0xA, 0xB, 0xC, 0xD, 0xE]),
        0u32..16,
        controller,
        0u32..128,
        any::<u32>(),
    )
        .prop_map(|(mt, group, status, channel, cc, data, word)| {
            let head = mt << 28 | group << 24 | status << 20 | channel << 16;
            if mt == 0x2 {
                Ump([head | cc << 8 | data, 0, 0, 0])
            } else {
                Ump([head | cc << 8, word, 0, 0])
            }
        });
    prop_oneof![any::<[u32; 4]>().prop_map(Ump), voice,]
}

proptest! {
    #![proptest_config(config())]

    /// **The MIDI 1.0 to MIDI 2.0 translation sends at most one packet per packet** (a
    /// `debug_assert` in `translate` fails the case otherwise), nothing it sends from a packet
    /// that decodes fails to decode, a MIDI 1.0 channel voice message comes out as a MIDI 2.0 one or not at all, and
    /// every other packet is passed on as it came (M2-104 D.3); a `flush` after it leaves
    /// nothing waiting.
    /// Spec: m2-104/d.3.1#1
    #[test]
    fn the_midi_2_translator_sends_one_decodable_packet_at_most(
        input in prop::collection::vec(packet(), 0..64),
    ) {
        let mut translator = Midi2Translator::new();
        for ump in input {
            let sent = translator.translate(ump);
            if let Some(out) = sent {
                // A packet no definition covers is passed on as it came; every other output
                // decodes.
                if ump.decode().is_ok() {
                    prop_assert!(out.decode().is_ok(), "{:08x?} -> {:08x?}", ump.0, out.0);
                }
                match ump.decode() {
                    Ok(Message::Midi1(address, _)) => {
                        prop_assert!(matches!(out.decode(), Ok(Message::Midi2(a, _)) if a == address));
                    }
                    _ => prop_assert_eq!(out, ump),
                }
            }
        }
        let mut flushed = 0;
        translator.flush(|_, out| {
            flushed += usize::from(matches!(out.decode(), Ok(Message::Midi2(..))));
        });
        let mut waiting = 0;
        translator.flush(|_, _| waiting += 1);
        prop_assert_eq!(waiting, 0);
        // At most one run per channel waits: 256 channels.
        prop_assert!(flushed <= 256);
    }

    /// **The MIDI 2.0 to MIDI 1.0 translation sends at most
    /// `MAX_MESSAGES` messages and `MAX_BYTES` bytes per packet** (D.2.3 gives four Control
    /// Changes), and each message is one the MIDI 1.0 byte stream parses whole.
    /// Spec: m2-104/d.2.3#1
    #[test]
    fn the_midi_1_translator_sends_at_most_four_messages_of_twelve_bytes(ump in packet()) {
        let translator = Midi1Translator::new();
        let (mut messages, mut bytes) = (0, 0);
        translator.translate(ump, |sent| {
            messages += 1;
            bytes += sent.as_slice().len();
            assert!(parse_exact(MidiGroup::MIN, sent.as_slice()).is_some(), "{:02x?}", sent.as_slice());
        });
        prop_assert!(messages <= Midi1Translator::MAX_MESSAGES);
        prop_assert!(bytes <= Midi1Translator::MAX_BYTES);
    }
}
