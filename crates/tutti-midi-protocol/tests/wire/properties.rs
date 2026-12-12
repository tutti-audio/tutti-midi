//! `is_panic_controller` reads the same facts `decode` does.

use proptest::prelude::*;
use tutti_midi_protocol::is_panic_controller;
use tutti_ump::{ControllerNumber, Message, Ump, Voice1, Voice2};

proptest! {
    /// `is_panic_controller` and `decode` agree on every packet that
    /// decodes: a Control Change of All Sound Off, All Notes Off or a mode
    /// switch (Omni Off, Omni On, Mono On, Poly On: 124 to 127), in either
    /// protocol.
    #[test]
    fn is_panic_controller_agrees_with_decode(
        mut w in any::<[u32; 4]>(),
        force in 0u8..4,
        pick in 0u8..4,
    ) {
        match force {
            0 => w[0] = 0x2000_0000 | (w[0] & 0x0FFF_FFFF),
            1 => w[0] = 0x4000_0000 | (w[0] & 0x0FFF_FFFF),
            // A Control Change of 120, 123, a mode switch or a random
            // controller, so the positive cases are common.
            2 => {
                let controller = [120, 123, 124 + (w[1] >> 1) % 4, (w[0] >> 8) & 0x7F][usize::from(pick)];
                let ty = if w[1] & 1 == 0 { 0x2000_0000 } else { 0x4000_0000 };
                w[0] = ty | (w[0] & 0x0F0F_00FF) | (0xB << 20) | (controller << 8);
            }
            _ => {}
        }
        if let Ok(message) = Ump(w).decode() {
            let panic = |controller: ControllerNumber| {
                controller == ControllerNumber::ALL_SOUND_OFF || controller.get() >= ControllerNumber::ALL_NOTES_OFF.get()
            };
            let by_decode = match message {
                Message::Midi1(_, Voice1::ControlChange { controller, .. })
                | Message::Midi2(_, Voice2::ControlChange { controller, .. }) => panic(controller),
                _ => false,
            };
            prop_assert_eq!(is_panic_controller(&Ump(w)), by_decode, "{:08x?}", w);
        }
    }
}
