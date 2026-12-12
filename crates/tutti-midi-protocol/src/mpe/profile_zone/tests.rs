use super::*;
use crate::{ControllerSupport, MpeFeatures, PitchBendSupport};
#[cfg(feature = "serde")]
use tutti_midi_mpe::MpeLayoutError;
use tutti_midi_mpe::{Mpe11Zone, MpeZone};
use tutti_ump::U7;

fn ch(n: u8) -> MidiChannel {
    MidiChannel::new(n).unwrap()
}

fn zone(z: MpeZone, n: u8) -> Mpe11Zone {
    Mpe11Zone::new(
        z,
        MemberCount::new(n).unwrap(),
        PitchBendSensitivity::MPE_MASTER_DEFAULT,
        PitchBendSensitivity::MPE_MEMBER_DEFAULT,
    )
}

fn pzone(manager: u8, channels: u8) -> ProfileZone {
    ProfileZone::new(
        MpeZoneSpan::new(ch(manager), MpeChannels::new(channels).unwrap())
            .expect("a layout that fits"),
        PitchBendSensitivity::MPE_PROFILE_DEFAULT,
    )
}

/// M2-120 section 4.8: a receiver that declared nothing is taken to use Pitch
/// Bend, Channel Pressure and Control Change 74, the three MPE uses by default.
#[test]
fn a_zone_starts_with_the_default_features_and_takes_others() {
    let default = pzone(0, 4).features();
    assert_eq!(default.pitch_bend, PitchBendSupport::Supported);
    assert_eq!(default.channel_pressure, ControllerSupport::ControlChange);
    assert_eq!(default.third_dimension, ControllerSupport::ControlChange);
    let declared = MpeFeatures {
        channel_pressure: ControllerSupport::Bipolar,
        ..default
    };
    assert_eq!(pzone(0, 4).mpe_features(declared).features(), declared);
    assert_ne!(pzone(0, 4).mpe_features(declared), pzone(0, 4));
}

/// M2-120 section 3.5: a Profile starts at 48 for the Manager and for every
/// Member, where MPE 1.1 starts the Manager at 2.
/// Spec: m2-120/3.5#4
#[test]
fn the_profile_defaults_the_manager_to_48_and_mpe_1_1_to_2() {
    assert_eq!(
        PitchBendSensitivity::MPE_PROFILE_DEFAULT,
        PitchBendSensitivity::from_semitones(U7::new(48).unwrap())
    );
    assert_eq!(
        PitchBendSensitivity::MPE_MEMBER_DEFAULT,
        PitchBendSensitivity::from_semitones(U7::new(48).unwrap())
    );
    assert_eq!(
        PitchBendSensitivity::MPE_MASTER_DEFAULT,
        PitchBendSensitivity::from_semitones(U7::new(2).unwrap())
    );
}

/// M2-120 appendix A: the Number of Channels counts the Manager and the
/// Members, and a zone is a Manager with at least one Member that fits in the
/// sixteen channels.
/// M2-120 section 2.2: the Manager is the zone's lowest channel, and the
/// Members are the channels above it, on any Manager.
#[test]
fn the_manager_is_the_lowest_channel_and_the_members_follow_it() {
    let z = pzone(4, 5);
    assert_eq!(z.layout().master_channel(), ch(4));
    assert_eq!(z.layout().channel_count().get(), 5);
    assert_eq!(z.layout().member_count().get(), 4);
    assert_eq!(
        z.layout()
            .member_channels()
            .map(MidiChannel::get)
            .collect::<Vec<_>>(),
        [5, 6, 7, 8]
    );
    for c in MidiChannel::all() {
        let (manager, member) = (c.get() == 4, (5..=8).contains(&c.get()));
        assert_eq!(z.layout().is_master_channel(c), manager, "channel {c:?}");
        assert_eq!(z.layout().is_member_channel(c), member, "channel {c:?}");
        assert_eq!(
            z.layout().handles_channel(c),
            manager || member,
            "channel {c:?}"
        );
    }
}

/// M2-120 section 3.4: zones never share a channel; a set refuses one that does,
/// and is the same set whichever order its zones were added.
/// Spec: m2-120/3.4#1
#[test]
fn profile_zones_never_share_a_channel_and_a_set_has_no_order() {
    let low = pzone(0, 4);
    let mid = pzone(4, 4);
    let high = pzone(8, 8);
    assert_eq!(ProfileZones::single(low).with(pzone(3, 2)), None);
    assert_eq!(ProfileZones::single(low).with(low), None);
    assert_eq!(ProfileZones::single(high).with(pzone(7, 2)), None);
    let a = ProfileZones::single(low)
        .with(mid)
        .and_then(|s| s.with(high))
        .expect("disjoint zones");
    let b = ProfileZones::single(high)
        .with(low)
        .and_then(|s| s.with(mid))
        .expect("disjoint zones");
    assert_eq!(a, b);
    assert_eq!(
        a.zones().map(|z| z.manager().get()).collect::<Vec<_>>(),
        [0, 4, 8]
    );
    assert_eq!(a.zone_of(ch(6)), Some(&mid));
    assert_eq!(a.zone_of(ch(8)), Some(&high));
}

/// Two channels is the least a Profile zone has, so eight zones fill the sixteen
/// channels and a ninth cannot be added.
#[test]
fn eight_profile_zones_fill_the_channels_and_a_ninth_is_refused() {
    let mut set = ProfileZones::single(pzone(0, 2));
    for manager in (2..16).step_by(2) {
        set = set.with(pzone(manager, 2)).expect("fits");
    }
    assert_eq!(set.zones().count(), ProfileZones::MAX);
    assert!(MidiChannel::all().all(|c| set.zone_of(c).is_some()));
    for manager in 0..15 {
        assert_eq!(set.with(pzone(manager, 2)), None, "manager {manager}");
    }
}

/// A zone sharing a channel with an earlier one is refused, whole (M2-120
/// section 3.4), and a list of no zone is no set.
#[test]
fn a_profile_zone_sharing_a_channel_with_an_earlier_one_is_refused() {
    let set = ProfileZones::single(pzone(8, 4));
    assert_eq!(set.with(pzone(10, 4)), None);
    assert_eq!(set.with(pzone(8, 4)), None);
    assert_eq!(
        set.with(pzone(0, 4)),
        Some(ProfileZones::single(pzone(0, 4)).with(pzone(8, 4)).unwrap())
    );
    assert_eq!(
        ProfileZones::try_from(vec![pzone(8, 4), pzone(10, 4), pzone(0, 4)]),
        Err(MpeZonesError::Overlap)
    );
    assert_eq!(
        ProfileZones::try_from(vec![pzone(8, 4), pzone(0, 4)]),
        Ok(ProfileZones::single(pzone(0, 4)).with(pzone(8, 4)).unwrap())
    );
    assert_eq!(
        ProfileZones::try_from(Vec::new()),
        Err(MpeZonesError::Empty)
    );
}

/// Both kinds keep a response for the members: the Profile's Channel Response,
/// and the mode an MPE 1.1 zone starts in.
#[test]
fn a_zone_keeps_its_channel_response() {
    let profile = pzone(0, 4);
    assert_eq!(profile.response(), ChannelResponse::Polyphonic);
    assert_eq!(
        profile
            .channel_response(ChannelResponse::Monophonic)
            .response(),
        ChannelResponse::Monophonic
    );
    let mpe11 = zone(MpeZone::Lower, 3);
    assert_eq!(mpe11.response(), ChannelResponse::Polyphonic);
    assert_eq!(
        mpe11
            .channel_response(ChannelResponse::Monophonic)
            .response(),
        ChannelResponse::Monophonic
    );
}

/// What each kind lays out, channels written 0-indexed: the lower zone's
/// master on channel 0 over members from 1, the upper zone's on channel 15
/// under members ending at 14, a Profile Manager under the Members above it.
#[test]
fn each_kind_lays_out_its_master_and_members() {
    // (layout, master, first member, member count), channels 0-indexed.
    let cases = [
        (zone(MpeZone::Lower, 1).layout(), 0, 1, 1),
        (zone(MpeZone::Lower, 15).layout(), 0, 1, 15),
        (zone(MpeZone::Upper, 1).layout(), 15, 14, 1),
        (zone(MpeZone::Upper, 4).layout(), 15, 11, 4),
        (zone(MpeZone::Upper, 15).layout(), 15, 0, 15),
        (pzone(0, 16).layout(), 0, 1, 15),
        (pzone(4, 5).layout(), 4, 5, 4),
        (pzone(14, 2).layout(), 14, 15, 1),
    ];
    for (layout, master, first, count) in cases {
        assert_eq!(layout.master_channel(), ch(master));
        assert_eq!(layout.first_member(), ch(first));
        assert_eq!(layout.member_count().get(), count);
        assert_eq!(layout.channel_count().get(), count + 1);
    }
}

#[cfg(feature = "serde")]
mod serde_tests {
    use super::*;

    /// A persisted Profile zone and set are read back through the check too.
    #[test]
    fn a_persisted_profile_zone_is_read_back_through_its_check() {
        let bipolar = MpeFeatures {
            channel_pressure: ControllerSupport::Bipolar,
            third_dimension: ControllerSupport::Unsupported,
            ..MpeFeatures::default()
        };
        let set = ProfileZones::single(
            pzone(0, 4)
                .channel_response(ChannelResponse::Monophonic)
                .mpe_features(bipolar),
        )
        .with(ProfileZone::new(
            MpeZoneSpan::new(ch(8), MpeChannels::new(8).unwrap()).unwrap(),
            PitchBendSensitivity::from_semitones(U7::new(24).unwrap()),
        ))
        .unwrap();
        let json = serde_json::to_string(&set).unwrap();
        let back = serde_json::from_str::<ProfileZones>(&json).unwrap();
        assert_eq!(back, set);
        assert_eq!(back.zone_of(ch(0)).unwrap().features(), bipolar);

        let mut bad = serde_json::to_value(pzone(0, 4)).unwrap();
        bad["member_count"] = 0.into();
        assert!(serde_json::from_value::<ProfileZone>(bad).is_err());
        let mut bad = serde_json::to_value(pzone(0, 4)).unwrap();
        bad["manager"] = 15.into();
        assert!(serde_json::from_value::<ProfileZone>(bad).is_err());
        let overlapping = serde_json::to_value([pzone(0, 4), pzone(3, 2)]).unwrap();
        assert!(serde_json::from_value::<ProfileZones>(overlapping).is_err());
    }

    /// A zone persisted before it carried features reads with the features of a
    /// receiver that answered nothing.
    #[test]
    fn a_persisted_zone_without_features_has_the_default() {
        let mut old = serde_json::to_value(pzone(0, 4)).unwrap();
        old.as_object_mut().unwrap().remove("features");
        let zone = serde_json::from_value::<ProfileZone>(old).unwrap();
        assert_eq!(zone, pzone(0, 4));
        assert_eq!(zone.features(), MpeFeatures::default());
    }

    /// A persisted layout is read back through its check: exactly the shapes
    /// the two kinds produce round-trip, and a master over members anywhere
    /// but channel 16 is refused with the layout's named error.
    #[test]
    fn a_persisted_layout_is_read_back_through_its_check() {
        for layout in [
            zone(MpeZone::Lower, 5).layout(),
            zone(MpeZone::Upper, 5).layout(),
            pzone(4, 5).layout(),
        ] {
            let json = serde_json::to_string(&layout).unwrap();
            assert_eq!(serde_json::from_str::<MpeLayout>(&json).unwrap(), layout);
        }
        // Master 10 directly over members 5 to 9.
        let json = r#"{"master":10,"first_member":5,"member_count":5}"#;
        let err = serde_json::from_str::<MpeLayout>(json).unwrap_err();
        assert!(
            err.to_string().contains(&MpeLayoutError.to_string()),
            "{err}"
        );
        // Master 3 beside neither end.
        let mut bad = serde_json::to_value(zone(MpeZone::Upper, 5).layout()).unwrap();
        bad["master"] = 3.into();
        assert!(serde_json::from_value::<MpeLayout>(bad).is_err());
    }
}
