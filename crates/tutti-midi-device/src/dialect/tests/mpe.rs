use super::*;

#[test]
fn an_mpe_profile_with_a_count_enables_a_zone_from_its_manager_channel_up() {
    // M2-120 §3.1: Set Profile On goes to the Manager Channel with a number of
    // Channels, the Manager included; the Members are the channels above it.
    let dialect = of(&speaking(Protocol::Midi2), &table(&[(channel(0), Some(8))])).unwrap();
    let Expression::Mpe(zones) = dialect.expression() else {
        panic!("an MPE block, got {dialect:?}");
    };
    let mut all = zones.zones();
    let (Some(zone), None) = (all.next(), all.next()) else {
        panic!("one zone, got {zones:?}");
    };
    assert_eq!(zone.manager(), ch(0));
    assert_eq!(zone.channels().get(), 8);
    assert!(zone.members().eq((1..8).map(ch)));
}

#[test]
fn mpe_over_midi_1_is_the_same_zone_in_the_other_voice() {
    // M2-120 §2.2: the Profile carries MIDI 1.0 or MIDI 2.0 messages.
    let reports = table(&[(channel(2), Some(4))]);
    let one = of(&speaking(Protocol::Midi1), &reports).unwrap();
    let two = of(&speaking(Protocol::Midi2), &reports).unwrap();
    assert_eq!(one.expression(), two.expression());
    assert_ne!(one.voice(), two.voice());
}

#[test]
fn two_mpe_profiles_on_separate_channels_are_two_zones_in_order() {
    // M2-120 §3.4: several Profiles are several zones on channels that do not overlap.
    let reports = table(&[(channel(8), Some(8)), (channel(0), Some(8))]);
    let dialect = of(&speaking(Protocol::Midi2), &reports).unwrap();
    let Expression::Mpe(zones) = dialect.expression() else {
        panic!("MPE");
    };
    let managers: Vec<u8> = zones.zones().map(|z| z.manager().get()).collect();
    assert_eq!(managers, [0, 8]);
    assert_eq!(zones.zone_of(ch(7)).unwrap().manager(), ch(0));
    assert_eq!(zones.zone_of(ch(8)).unwrap().manager(), ch(8));
}

/// Spec: m2-120/3.4#1
#[test]
fn overlapping_mpe_profiles_are_refused() {
    // M2-120 §3.4: two enabled Profiles shall not share a channel.
    let reports = table(&[(channel(0), Some(4)), (channel(3), Some(4))]);
    assert_eq!(
        of(&speaking(Protocol::Midi2), &reports),
        Err(DialectError::Mpe(MpeTableError::Overlap(MpeOverlapError {
            held: MpeZoneSpan::new(ch(0), MpeChannels::new(4).unwrap()).unwrap(),
            added: MpeZoneSpan::new(ch(3), MpeChannels::new(4).unwrap()).unwrap(),
        })))
    );
}

/// Spec: m2-120/3.4#1
#[test]
fn zones_that_touch_are_not_overlapping() {
    let reports = table(&[(channel(0), Some(4)), (channel(4), Some(4))]);
    assert!(of(&speaking(Protocol::Midi2), &reports).is_ok());
}

#[test]
fn a_zone_needs_a_manager_and_a_member_and_fits_in_sixteen_channels() {
    // M2-120 §2.1: a Manager Channel and one or more Member Channels.
    for (manager, count) in [(0, 1), (0, 0), (15, 2), (4, 13), (0, 17)] {
        let reports = table(&[(channel(manager), Some(count))]);
        assert!(
            matches!(
                of(&speaking(Protocol::Midi2), &reports),
                Err(DialectError::Mpe(MpeTableError::NotAZone { .. }))
            ),
            "{count} channels from {manager}"
        );
    }
}

#[test]
fn an_enabled_mpe_profile_of_unknown_width_is_not_guessed() {
    let reports = table(&[(channel(1), None)]);
    assert_eq!(
        of(&speaking(Protocol::Midi2), &reports),
        Err(DialectError::Mpe(MpeTableError::ChannelsUnknown(ch(1))))
    );
}

#[test]
fn mpe_enabled_on_the_group_or_block_is_refused() {
    // M2-120 §3.1: the Profile is enabled by a message to the Manager Channel.
    for address in [CiDeviceId::Group, CiDeviceId::FunctionBlock] {
        let reports = table(&[(address, Some(8))]);
        assert_eq!(
            of(&speaking(Protocol::Midi2), &reports),
            Err(DialectError::Mpe(MpeTableError::NotOnChannel(address)))
        );
    }
}

#[test]
fn a_disabled_mpe_profile_is_no_zone() {
    // M2-102 §7.3.3: a supported Profile that is not enabled does not apply.
    let mut peer = ProfileInitiator::new(
        Muid::new(OURS).unwrap(),
        Muid::new(PEER).unwrap(),
        Instant::now(),
        &mut Vec::new(),
    );
    peer.on_message(
        &Decoded::Message(CiMessage::ProfileDisabled {
            source: Muid::new(PEER).unwrap(),
            format: ProfileFormat::current(target(channel(0), 8)),
            profile: ProfileZone::PROFILE,
        }),
        Instant::now(),
        &mut Vec::new(),
    );
    assert_eq!(
        *of(&speaking(Protocol::Midi2), peer.table())
            .unwrap()
            .expression(),
        Expression::Channelized
    );
}
