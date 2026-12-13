//! Function Block discovery: what a peer sends of its blocks, read and repaired, and what ends the step.

use super::*;

// Function Blocks that do not all arrive: the protocol is chosen, so the
// connection ends with the blocks it has after the retries, not as MIDI 1.0.
#[test]
fn missing_function_blocks_end_the_connection_with_what_came() {
    let t0 = Instant::now();
    let mut c = in_blocks(t0, 2);
    assert_eq!(c.on_message(info_of(0), at(t0, 20)), DiscoveryAction::Wait);
    // The Info of block 1 is missing: no grace, the step retries.
    assert_eq!(c.deadline(), Some(at(t0, 1000)));
    assert_eq!(
        c.on_timeout(at(t0, 1000)),
        DiscoveryAction::Send(Ump::masked([0xF010_FF03, 0, 0, 0]))
    );
    c.on_timeout(at(t0, 2000));
    assert_eq!(
        c.on_timeout(at(t0, 3000)),
        DiscoveryAction::Ended(DiscoveryEnding::Negotiated)
    );
    assert_eq!(
        learned(&c).configuration().protocol,
        Field::Value(Protocol::Midi1)
    );
    // The block that never came is an inactive placeholder, which leaves the Endpoint no
    // longer static: a hole in a static set is not one.
    let learned = learned(&c);
    assert_eq!(
        learned.block_count(),
        function_block::Count::new(2).unwrap()
    );
    assert!(learned.block(id(0)).unwrap().active());
    assert!(!learned.block(id(1)).unwrap().active());
    assert!(!learned.static_blocks());
}

// A peer that sends no Name for a block with no name gets the grace after the last
// Info, and the connection then ends with what it has.
#[test]
fn a_peer_that_sends_no_name_ends_after_the_grace() {
    let t0 = Instant::now();
    let mut c = in_blocks(t0, 1);
    assert_eq!(c.on_message(info_of(0), at(t0, 20)), DiscoveryAction::Wait);
    assert_eq!(c.deadline(), Some(at(t0, 120)));
    assert_eq!(c.on_timeout(at(t0, 119)), DiscoveryAction::Wait);
    assert_eq!(
        c.on_timeout(at(t0, 120)),
        DiscoveryAction::Ended(DiscoveryEnding::Negotiated)
    );
    assert_eq!(learned(&c).block(id(0)).unwrap().name().as_str(), "");
    assert_eq!(c.deadline(), None);
}

// A Name that follows its block's Info within the grace is kept, and when every
// block has both the connection ends without waiting.
#[test]
fn a_name_within_the_grace_is_kept() {
    let t0 = Instant::now();
    let mut c = in_blocks(t0, 2);
    c.on_message(info_of(0), t0);
    c.on_message(info_of(1), at(t0, 5));
    assert_eq!(c.deadline(), Some(at(t0, 105)));
    assert_eq!(
        c.on_message(block_name_packet(0, Form::Complete, b"zero"), at(t0, 10)),
        DiscoveryAction::Wait
    );
    let a = c.on_message(block_name_packet(1, Form::Complete, b"one"), at(t0, 20));
    assert_eq!(a, DiscoveryAction::Ended(DiscoveryEnding::Negotiated));
    assert_eq!(learned(&c).block(id(0)).unwrap().name().as_str(), "zero");
    assert_eq!(learned(&c).block(id(1)).unwrap().name().as_str(), "one");
}

// §7.1.7: the numbers are `0..NFB`, NFB being what Endpoint Info declared. An
// Info for another number is not a block of this Endpoint, before or after the
// ending, and does not raise the count the connection waits for.
#[test]
fn a_block_outside_the_declared_count_is_not_read() {
    let t0 = Instant::now();
    let mut c = in_blocks_declaring(t0, 2, false);
    c.on_message(info_of(5), t0);
    assert_eq!(c.dropped(), Losses::lost(1));
    c.on_message(info_of(0), t0);
    c.on_message(info_of(1), t0);
    c.on_message(block_name_packet(0, Form::Complete, b"a"), t0);
    assert_eq!(
        c.on_message(block_name_packet(1, Form::Complete, b"b"), t0),
        DiscoveryAction::Ended(DiscoveryEnding::Negotiated)
    );
    assert_eq!(c.on_message(info_of(6), at(t0, 10)), DiscoveryAction::Wait);
    assert_eq!(c.dropped(), Losses::lost(2));
    assert_eq!(learned(&c).blocks().len(), 2);
}

// §7.1.7: Function Block numbers are 0 to 31, so an Endpoint Info that declares
// more is refused, not clamped: the Endpoint is never heard, and the step ends
// as a silent peer's does.
#[test]
fn a_declared_count_above_32_is_refused() {
    let t0 = Instant::now();
    let (mut c, _) = EndpointDiscovery::new(t0);
    // A count of 33 or more is reserved, so no sender builds one: it is read
    // from the packet, as a peer's is.
    let info = |count: u8| {
        Ump::masked([0xF001_0101, u32::from(count) << 24 | 0x300, 0, 0])
            .decode()
            .unwrap()
    };
    assert_eq!(c.on_message(info(33), t0), DiscoveryAction::Wait);
    assert_eq!(
        c.on_message(notification(Protocol::Midi2, false, false), t0),
        DiscoveryAction::Wait
    );
    assert_eq!(c.dropped(), Losses::lost(1));
    c.on_timeout(at(t0, 1000));
    c.on_timeout(at(t0, 2000));
    assert_eq!(
        c.on_timeout(at(t0, 3000)),
        DiscoveryAction::Ended(DiscoveryEnding::Midi1Fallback)
    );
    // 32 is the most there are, and is heard: with the Notification it is asked for MIDI 2.0.
    let (mut c, _) = EndpointDiscovery::new(t0);
    assert_eq!(c.on_message(info(32), t0), DiscoveryAction::Wait);
    assert_eq!(
        c.on_message(notification(Protocol::Midi1, false, false), t0),
        DiscoveryAction::Send(Ump::masked([0xF005_0200, 0, 0, 0]))
    );
    assert_eq!(c.dropped(), Losses::ZERO);
}

// §7.1.8: a static Endpoint has no inactive Function Blocks, each having
// the bit set: a block it sent
// inactive is read active. An Endpoint that is not static may.
#[test]
fn a_static_endpoints_inactive_block_is_read_active() {
    let t0 = Instant::now();
    let inactive = |n| {
        let Message::Stream(Stream::FunctionBlockInfo(mut info)) = info_of(n) else {
            unreachable!()
        };
        info.active = false;
        stream(Stream::FunctionBlockInfo(info))
    };
    let block = read_block(in_blocks_declaring(t0, 1, true), t0, inactive(0));
    assert!(block.active());
    let block = read_block(in_blocks_declaring(t0, 1, false), t0, inactive(0));
    assert!(!block.active());
}

// §7.1.8: a hint the direction rules out is read as undeclared, and the block
// is kept.
#[test]
fn a_hint_the_direction_rules_out_is_read_as_unknown() {
    let t0 = Instant::now();
    let hinted = |direction, ui_hint| {
        let Message::Stream(Stream::FunctionBlockInfo(mut info)) = info_of(0) else {
            unreachable!()
        };
        info.direction = direction;
        info.ui_hint = ui_hint;
        read_block(
            in_blocks(t0, 1),
            t0,
            stream(Stream::FunctionBlockInfo(info)),
        )
        .ui_hint()
    };
    assert_eq!(
        hinted(
            Field::Value(function_block::Direction::Output),
            function_block::UiHint::Receiver
        ),
        function_block::UiHint::Unknown
    );
    assert_eq!(
        hinted(
            Field::Value(function_block::Direction::Input),
            function_block::UiHint::Sender
        ),
        function_block::UiHint::Unknown
    );
    assert_eq!(
        hinted(
            Field::Value(function_block::Direction::Output),
            function_block::UiHint::Sender
        ),
        function_block::UiHint::Sender
    );
}

// §7.1.8: a MIDI 1.0 Port spans exactly one Group: a block that says both is read as a block of the Endpoint's protocol, not
// as a port.
#[test]
fn a_midi1_port_over_several_groups_is_read_as_a_plain_block() {
    let t0 = Instant::now();
    let info = |span: u8| {
        let Message::Stream(Stream::FunctionBlockInfo(mut info)) = info_of(0) else {
            unreachable!()
        };
        info.midi1 = Some(Field::Value(function_block::Midi1Bandwidth::Unrestricted));
        info.groups_spanned = function_block::GroupSpan::new(span).unwrap().into();
        stream(Stream::FunctionBlockInfo(info))
    };
    assert_eq!(read_block(in_blocks(t0, 1), t0, info(2)).midi1(), None);
    assert_eq!(
        read_block(in_blocks(t0, 1), t0, info(1)).midi1(),
        Some(function_block::Midi1Bandwidth::Unrestricted)
    );
}

// §7.1.4: a name arrives as a Start, Continues and an End. A packet with no Start before it
// is no name, and what the discovery refuses it counts, once.
#[test]
fn a_name_packet_that_lost_its_start_is_counted() {
    let t0 = Instant::now();
    let (mut c, _) = EndpointDiscovery::new(t0);
    c.on_message(name_packet(Form::End, b"orphan"), t0);
    assert_eq!(c.dropped(), Losses::lost(1));
    c.on_message(name_packet(Form::Continue, b"orphan"), t0);
    assert_eq!(c.dropped(), Losses::lost(2));
}

// Function Block Name packets of two blocks may interleave (M2-104 7.1, 7.1.9):
// each name assembles from its own block's packets only.
#[test]
fn block_names_of_two_blocks_do_not_mix() {
    let t0 = Instant::now();
    let mut c = in_blocks(t0, 2);
    c.on_message(info_of(0), t0);
    c.on_message(info_of(1), t0);
    c.on_message(block_name_packet(0, Form::Start, b"0123456789abc"), t0);
    c.on_message(block_name_packet(1, Form::Start, b"ABCDEFGHIJKLM"), t0);
    c.on_message(block_name_packet(0, Form::End, b"def"), t0);
    // Both names are in, with both Infos: discovery ends at once, before the grace.
    assert_eq!(
        c.on_message(block_name_packet(1, Form::End, b"end"), t0),
        DiscoveryAction::Ended(DiscoveryEnding::Negotiated)
    );
    let name = |n| learned(&c).block(id(n)).unwrap().name().as_str();
    assert_eq!(name(0), "0123456789abcdef");
    assert_eq!(name(1), "ABCDEFGHIJKLMend");
}
