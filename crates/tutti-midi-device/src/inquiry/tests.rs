use super::*;

use tutti_midi_testing::device_identity_one_byte_manufacturer as identity;

/// A new inquiry and the request it sends first.
fn begin(group: MidiGroup, now: Instant) -> (IdentityInquiry, InquiryAction) {
    let mut out = Vec::new();
    let inquiry = IdentityInquiry::new(group, now, &mut out);
    let [first] = out[..] else {
        panic!("a new inquiry sends its request alone, not {out:?}");
    };
    (inquiry, first)
}

/// The one action an inquiry takes on a call, or `None` when it takes none.
trait Drive {
    fn replied(&mut self, identity: DeviceIdentity) -> Option<InquiryAction>;
    fn elapsed(&mut self, now: Instant) -> Option<InquiryAction>;
}

impl Drive for IdentityInquiry {
    fn replied(&mut self, identity: DeviceIdentity) -> Option<InquiryAction> {
        let mut out = Vec::new();
        self.on_reply(identity, &mut out);
        assert!(out.len() <= 1, "one action a call, got {out:?}");
        out.pop()
    }

    fn elapsed(&mut self, now: Instant) -> Option<InquiryAction> {
        let mut out = Vec::new();
        self.on_timeout(now, &mut out);
        assert!(out.len() <= 1, "one action a call, got {out:?}");
        out.pop()
    }
}

/// M1 p.40: the request is `F0 7E 7F 06 01 F7`. As SysEx7 UMP (M2-104 §7.7) the
/// payload `7E 7F 06 01` is one complete packet of four bytes: type 3, the
/// Group, status 0, count 4, then the bytes.
#[test]
fn the_request_is_the_all_call_identity_request_in_one_sysex7_packet() {
    let t0 = Instant::now();
    let (_, first) = begin(MidiGroup::new(5).unwrap(), t0);
    let InquiryAction::Send(packet) = first else {
        panic!("the first step is the request, got {first:?}");
    };
    assert_eq!(packet.words(), [0x3504_7E7F, 0x0601_0000]);
}

#[test]
fn a_reply_answers_once_and_ends_the_inquiry() {
    let t0 = Instant::now();
    let (mut inquiry, _) = begin(MidiGroup::new(0).unwrap(), t0);
    assert_eq!(inquiry.deadline(), Some(t0 + INQUIRY_TIMEOUT));
    assert_eq!(
        inquiry.replied(identity()),
        Some(InquiryAction::Answered(identity()))
    );
    assert!(inquiry.is_done());
    assert_eq!(inquiry.deadline(), None);
    assert_eq!(inquiry.replied(identity()), None);
    assert_eq!(inquiry.elapsed(t0 + INQUIRY_TIMEOUT * 5), None);
}

#[test]
fn silence_sends_the_request_once_more_after_the_timeout() {
    let t0 = Instant::now();
    let (mut inquiry, first) = begin(MidiGroup::new(0).unwrap(), t0);
    let early = t0 + INQUIRY_TIMEOUT - Duration::from_millis(1);
    assert_eq!(inquiry.elapsed(early), None);
    let retry = inquiry.elapsed(t0 + INQUIRY_TIMEOUT);
    assert_eq!(retry, Some(first), "the retry is the same request");
    // The wait restarts from the retry.
    assert_eq!(
        inquiry.deadline(),
        Some(t0 + INQUIRY_TIMEOUT + INQUIRY_TIMEOUT)
    );
    // And a reply to the retry still answers.
    assert_eq!(
        inquiry.replied(identity()),
        Some(InquiryAction::Answered(identity()))
    );
}

#[test]
fn a_device_that_never_answers_costs_two_sends_and_then_nothing_hangs() {
    let t0 = Instant::now();
    let (mut inquiry, _) = begin(MidiGroup::new(0).unwrap(), t0);
    let mut sends = 1;
    let mut now = t0;
    let mut ended = false;
    for _ in 0..10 {
        now += INQUIRY_TIMEOUT;
        match inquiry.elapsed(now) {
            Some(InquiryAction::Send(_)) => sends += 1,
            Some(InquiryAction::GaveUp) => {
                ended = true;
                break;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(ended, "the inquiry gives up");
    assert_eq!(sends, INQUIRY_ATTEMPTS);
    assert!(inquiry.is_done());
    assert_eq!(inquiry.deadline(), None);
    // A reply after giving up is ignored, and nothing more is sent.
    assert_eq!(inquiry.replied(identity()), None);
    assert_eq!(inquiry.elapsed(now + INQUIRY_TIMEOUT), None);
}
