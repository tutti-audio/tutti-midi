use std::sync::Arc;

use tutti_midi_ci::{
    CiAction, CiCategories, CiDevice, CiDeviceId, CiMessage, Decoded, Initiator, MaxSysexSize,
    Muid, OfferError, ProfileChannels, ProfileFormat, ProfileId, ProfileInitiator, ProfileList,
    ProfileLists, ProfileOffer, ProfileOfferEntry, ProfileState,
};
use tutti_ump::stream::{DeviceIdentity, SoftwareRevision};
use tutti_ump::{ManufacturerId, MidiChannel, U7};
use web_time::Instant;

use super::*;
use crate::testing::{OURS, PEER, channel, header_from, sent, target_at};

fn zone(manager: u8, channels: u8) -> MpeZoneSpan {
    MpeZoneSpan::new(
        MidiChannel::new(manager).unwrap(),
        MpeChannels::new(channels).unwrap(),
    )
    .unwrap()
}

/// An Initiator whose inquiry is over.
fn known() -> ProfileInitiator {
    let (mut i, _) = ProfileInitiator::new(
        Muid::new(OURS).unwrap(),
        Muid::new(PEER).unwrap(),
        Instant::now(),
    );
    i.on_message(
        &Decoded::Message(CiMessage::ProfileReply {
            header: header_from(PEER, CiDeviceId::FunctionBlock),
            destination: Muid::new(OURS).unwrap(),
            profiles: ProfileLists::default(),
        }),
        Instant::now(),
    );
    i
}

fn reply(address: CiDeviceId, enabled: &[ProfileId], disabled: &[ProfileId]) -> Decoded {
    Decoded::Message(CiMessage::ProfileReply {
        header: header_from(PEER, address),
        destination: Muid::new(OURS).unwrap(),
        profiles: ProfileLists::new(
            ProfileList::try_from(enabled.to_vec()).unwrap(),
            ProfileList::try_from(disabled.to_vec()).unwrap(),
        ),
    })
}

fn enabled(address: CiDeviceId, p: ProfileId, channels: u16) -> Decoded {
    Decoded::Message(CiMessage::ProfileEnabled {
        source: Muid::new(PEER).unwrap(),
        format: ProfileFormat::current(target_at(address, channels)),
        profile: p,
    })
}

fn disabled(address: CiDeviceId, p: ProfileId, channels: u16) -> Decoded {
    Decoded::Message(CiMessage::ProfileDisabled {
        source: Muid::new(PEER).unwrap(),
        format: ProfileFormat::current(target_at(address, channels)),
        profile: p,
    })
}

/// M2-120 §3.4: the zones of the Profile enabled share no Channel; each is
/// read from the Number of Channels of its Enabled Report.
#[test]
fn the_enabled_mpe_zones_are_those_of_the_reported_channel_counts() {
    let mut i = known();
    i.on_message(&enabled(channel(8), ProfileId::MPE, 3), Instant::now());
    i.on_message(&enabled(channel(0), ProfileId::MPE, 4), Instant::now());
    let found = mpe_zones(i.table());
    let zones: Vec<_> = found.zones.unwrap().zones().collect();
    assert_eq!(zones, [zone(0, 4), zone(8, 3)]);
    assert!(found.refused.is_empty());
}

/// M2-120 §3.4: a zone that shares a Channel with a lower one is not held, and
/// the overlap names both.
#[test]
fn an_mpe_zone_over_a_held_zone_is_refused_with_the_overlap() {
    let mut i = known();
    i.on_message(&enabled(channel(0), ProfileId::MPE, 4), Instant::now());
    i.on_message(&enabled(channel(2), ProfileId::MPE, 3), Instant::now());
    let found = mpe_zones(i.table());
    let zones: Vec<_> = found.zones.unwrap().zones().collect();
    assert_eq!(zones, [zone(0, 4)]);
    assert_eq!(
        found.refused,
        [MpeOverlapError {
            held: zone(0, 4),
            added: zone(2, 3)
        }]
    );
}

/// An MPE Profile that is not enabled with a count that makes a zone is no
/// zone: a count of one, a disabled Profile, one enabled on the Group, and one
/// a Version 1 peer lists with no count.
#[test]
fn an_mpe_profile_that_makes_no_zone_is_not_one() {
    let mut i = known();
    i.on_message(&enabled(channel(0), ProfileId::MPE, 1), Instant::now());
    i.on_message(&disabled(channel(4), ProfileId::MPE, 4), Instant::now());
    i.on_message(
        &enabled(CiDeviceId::Group, ProfileId::MPE, 4),
        Instant::now(),
    );
    i.on_message(&reply(channel(8), &[ProfileId::MPE], &[]), Instant::now());
    assert_eq!(mpe_zones(i.table()), EnabledMpeZones::default());
}

fn identity() -> DeviceIdentity {
    DeviceIdentity {
        manufacturer: ManufacturerId::try_from([
            U7::new(0).unwrap(),
            U7::new(0x21).unwrap(),
            U7::new(0x09).unwrap(),
        ])
        .unwrap(),
        family: [U7::new(1).unwrap(), U7::new(2).unwrap()],
        model: [U7::new(3).unwrap(), U7::new(4).unwrap()],
        revision: SoftwareRevision::from([
            U7::new(5).unwrap(),
            U7::new(6).unwrap(),
            U7::new(7).unwrap(),
            U7::new(8).unwrap(),
        ]),
    }
}

/// A device that asks the MPE rule and offers `offer`.
fn device(offer: &ProfileOffer) -> (CiDevice<impl FnMut() -> u32>, Muid) {
    let (device, _) = CiDevice::new(
        identity(),
        CiCategories::empty(),
        MaxSysexSize::new(512).unwrap(),
        || OURS,
        Instant::now(),
    );
    let mut device = device.profile_rule(Arc::new(MpeProfileRule));
    let _ = device.offer_profiles(offer);
    let own = device.muid();
    (device, own)
}

fn set_on(own: Muid, address: CiDeviceId, channels: u16, profile: ProfileId) -> Decoded {
    Decoded::Message(CiMessage::SetProfileOn {
        source: Muid::new(PEER).unwrap(),
        format: ProfileFormat::current(target_at(address, channels)),
        destination: own,
        profile,
    })
}

/// What a Report says: its state, address, Profile and count.
fn reports(actions: &[CiAction]) -> Vec<(ProfileState, CiDeviceId, ProfileId, ProfileChannels)> {
    sent(actions)
        .into_iter()
        .filter_map(|message| match message {
            CiMessage::ProfileEnabled {
                format, profile, ..
            } => Some((
                ProfileState::Enabled,
                format.address(),
                *profile,
                format.channels()?,
            )),
            CiMessage::ProfileDisabled {
                format, profile, ..
            } => Some((
                ProfileState::Disabled,
                format.address(),
                *profile,
                format.channels()?,
            )),
            _ => None,
        })
        .collect()
}

fn mpe() -> ProfileOfferEntry {
    ProfileOfferEntry::new(ProfileChannels::new(15).unwrap())
}

/// Spec: m2-120/3.4#2
#[test]
fn an_mpe_zone_that_shares_a_channel_with_an_enabled_zone_is_refused() {
    let offer = ProfileOffer::try_from(vec![
        (channel(0), ProfileId::MPE, mpe()),
        (channel(7), ProfileId::MPE, mpe()),
        (channel(8), ProfileId::MPE, mpe()),
    ])
    .unwrap();
    let (mut device, own) = device(&offer);
    let now = Instant::now();
    let first = device.on_message(&set_on(own, channel(0), 8, ProfileId::MPE), now);
    assert_eq!(reports(&first)[0].0, ProfileState::Enabled);
    // Channels 8..=15 follow Manager 0's zone of 8 Channels: a zone from Channel 7 is shared.
    let second = device.on_message(&set_on(own, channel(7), 4, ProfileId::MPE), now);
    assert_eq!(
        reports(&second),
        [(
            ProfileState::Disabled,
            channel(7),
            ProfileId::MPE,
            ProfileChannels::new(15).unwrap()
        )]
    );
    assert_eq!(second.len(), 1);
    // A zone clear of the first is accepted, and the two are held together.
    let clear = device.on_message(&set_on(own, channel(8), 8, ProfileId::MPE), now);
    assert_eq!(
        reports(&clear)[0].0,
        ProfileState::Enabled,
        "Channels 8 to 15 are free"
    );
    let zones = mpe_zones(device.profiles());
    assert!(zones.refused.is_empty());
    assert_eq!(zones.zones.map(|set| set.zones().count()), Some(2));
}

#[test]
fn an_mpe_count_that_is_no_zone_is_refused() {
    let offer = ProfileOffer::try_from(vec![(channel(0), ProfileId::MPE, mpe())]).unwrap();
    let (mut device, own) = device(&offer);
    let actions = device.on_message(&set_on(own, channel(0), 1, ProfileId::MPE), Instant::now());
    assert_eq!(reports(&actions)[0].0, ProfileState::Disabled);
}

/// Spec: m2-120/3.4#1
#[test]
fn an_offer_refuses_an_mpe_zone_that_is_no_zone_or_overlaps_an_enabled_one() {
    let mpe = |n| mpe().enabled(ProfileChannels::new(n).unwrap());
    let mpe_at = |zones: &[(u8, u16)]| {
        ProfileOffer::try_from(
            zones
                .iter()
                .map(|&(at, n)| (channel(at), ProfileId::MPE, mpe(n)))
                .collect::<Vec<_>>(),
        )
        .and_then(|offer| offer.admitted(&MpeProfileRule))
    };
    let refused = |at: u8| OfferError::NotAdmitted {
        address: channel(at),
        profile: ProfileId::MPE,
    };
    // One Channel is a Manager alone; Channel 15 with two runs past Channel 16.
    assert_eq!(mpe_at(&[(0, 1)]), Err(refused(0)));
    assert_eq!(mpe_at(&[(15, 2)]), Err(refused(15)));
    assert_eq!(mpe_at(&[(0, 8), (7, 2)]), Err(refused(7)));
    // A clear zone is accepted, a disabled entry is no zone, and a later entry for the same
    // Channel replaces the earlier one, not overlapping it.
    assert!(mpe_at(&[(0, 8), (8, 8)]).is_ok());
    assert!(mpe_at(&[(0, 8), (0, 4)]).is_ok());
    assert!(
        ProfileOffer::try_from(vec![
            (channel(0), ProfileId::MPE, mpe(8)),
            (
                channel(7),
                ProfileId::MPE,
                ProfileOfferEntry::new(ProfileChannels::new(15).unwrap())
            ),
        ])
        .and_then(|offer| offer.admitted(&MpeProfileRule))
        .is_ok()
    );
}

#[test]
fn a_refusal_the_table_already_holds_never_blocks_a_zone_that_is_clear() {
    // Two enabled zones that share Channels, which an admitted offer cannot make.
    let mpe_enabled = |count| mpe().enabled(ProfileChannels::new(count).unwrap());
    let offer = ProfileOffer::try_from(vec![
        (channel(0), ProfileId::MPE, mpe_enabled(8)),
        (channel(4), ProfileId::MPE, mpe_enabled(4)),
        (channel(12), ProfileId::MPE, mpe()),
    ])
    .unwrap();
    let (mut device, own) = device(&offer);
    assert!(!mpe_zones(device.profiles()).refused.is_empty());
    let actions = device.on_message(&set_on(own, channel(12), 2, ProfileId::MPE), Instant::now());
    assert_eq!(reports(&actions)[0].0, ProfileState::Enabled);
}
