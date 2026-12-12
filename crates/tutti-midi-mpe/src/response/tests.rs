use super::*;

/// M2-120 section 3.6.3: the notification's data is one byte, 0x00 or 0x01.
#[test]
fn a_channel_response_is_one_byte_of_0_or_1() {
    assert_eq!(
        ChannelResponse::from_data(&[0x00]),
        Some(ChannelResponse::Polyphonic)
    );
    assert_eq!(
        ChannelResponse::from_data(&[0x01]),
        Some(ChannelResponse::Monophonic)
    );
    assert_eq!(ChannelResponse::from_data(&[]), None);
    assert_eq!(ChannelResponse::from_data(&[0x02]), None);
    assert_eq!(ChannelResponse::from_data(&[0x00, 0x00]), None);
    for response in [ChannelResponse::Polyphonic, ChannelResponse::Monophonic] {
        assert_eq!(
            ChannelResponse::from_data(&response.to_data()),
            Some(response)
        );
    }
}
