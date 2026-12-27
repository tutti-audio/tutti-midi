use super::*;

fn socket_error(kind: io::ErrorKind) -> io::Error {
    io::Error::new(kind, "the OS said no")
}

/// Every variant, so a conversion or a display is pinned for each.
fn every_variant() -> Vec<Error> {
    vec![
        Error::invalid("fec", "1 to 3"),
        Error::refused("fec", "1 to 3", io::Error::other("underneath")),
        Error::Endpoint(SendError::SessionNotEstablished {
            state: tutti_network_midi::session::State::Idle,
        }),
        Error::socket(socket_error(io::ErrorKind::AddrInUse)),
        Error::Closed,
        Error::thread(socket_error(io::ErrorKind::WouldBlock)),
        Error::Panicked,
        Error::Mdns(mdns_sd::Error::DaemonShutdown),
        Error::Hostname(HostnameError),
        Error::from(discovery::Error::MissingKey("UMPEndpointName")),
        Error::ServiceInstanceName(BoundedTextError::TooLong { max: 63 }),
        Error::NoAddress,
    ]
}

#[test]
fn the_error_is_clone_send_and_sync() {
    fn assert_traits<T: Clone + Send + Sync + 'static>() {}
    assert_traits::<Error>();
}

/// A refused setting reads `setting: rule` and keeps the type's error as its source.
#[test]
fn a_refused_setting_names_the_setting_and_the_rule_and_keeps_its_source() {
    let with_source = Error::refused("fec", "1 to 3", io::Error::other("underneath"));
    assert_eq!(with_source.to_string(), "fec: 1 to 3");
    assert_eq!(with_source.source().unwrap().to_string(), "underneath");
    let without = Error::invalid("min_wait", "must not be zero");
    assert_eq!(without.to_string(), "min_wait: must not be zero");
    assert!(without.source().is_none());
}

/// A peer that refuses UMP Data is not reported as a missing Session: the text and the
/// `io::ErrorKind` differ.
#[test]
fn a_peer_that_does_not_support_ump_data_is_not_reported_as_no_session() {
    let error = Error::Endpoint(SendError::NotSupportedByPeer);
    assert_eq!(error.to_string(), "the peer does not support sending MIDI");
    assert_eq!(io::Error::from(error).kind(), io::ErrorKind::Unsupported);
}

#[test]
fn each_variant_displays_its_own_text() {
    let texts: Vec<String> = every_variant().iter().map(ToString::to_string).collect();
    assert_eq!(
        texts,
        [
            "fec: 1 to 3",
            "fec: 1 to 3",
            "no session is established",
            "the socket failed",
            "the link is closed",
            "the link's thread could not start",
            "the link's thread panicked",
            "mDNS failed",
            "the host name cannot be used in a DNS record",
            "the TXT record does not describe a Host",
            "the service instance name is not a DNS label",
            "the service has no address",
        ]
    );
}

/// A clone has the same text and the same source chain: the socket's own error is shared, not
/// rebuilt from its message.
#[test]
fn a_clone_keeps_the_source_chain() {
    let error = Error::socket(socket_error(io::ErrorKind::AddrInUse));
    let again = error.clone();
    let source = again.source().unwrap().downcast_ref::<io::Error>().unwrap();
    assert_eq!(source.kind(), io::ErrorKind::AddrInUse);
    assert_eq!(again.to_string(), error.to_string());
    let Error::Socket(a) = &error else { panic!() };
    let Error::Socket(b) = &again else { panic!() };
    assert!(Arc::ptr_eq(a, b));
}

/// The kind a variant converts to, and that the crate's error stays the `io::Error`'s source.
#[test]
fn an_error_converts_to_an_io_error_with_a_kind_and_keeps_itself_as_its_source() {
    use io::ErrorKind as K;
    let kinds: Vec<K> = every_variant()
        .into_iter()
        .map(|e| io::Error::from(e).kind())
        .collect();
    assert_eq!(
        kinds,
        [
            K::InvalidInput,
            K::InvalidInput,
            K::NotConnected,
            K::AddrInUse,
            K::BrokenPipe,
            K::WouldBlock,
            K::Other,
            K::Other,
            K::InvalidInput,
            K::InvalidData,
            K::InvalidInput,
            K::InvalidData,
        ]
    );
    let io_error = io::Error::from(Error::Closed);
    let inner = io_error.get_ref().unwrap();
    assert!(matches!(inner.downcast_ref::<Error>(), Some(Error::Closed)));
}

/// `?` turns the crate's error into an `io::Error`.
#[test]
fn the_question_mark_converts_into_an_io_result() {
    fn fails() -> io::Result<()> {
        Err(Error::Panicked)?;
        Ok(())
    }
    assert_eq!(fails().unwrap_err().kind(), io::ErrorKind::Other);
}

/// The `From` impls of the mDNS causes fill the variant of the same name.
#[test]
fn each_mdns_cause_converts_into_its_variant() {
    assert!(matches!(
        Error::from(mdns_sd::Error::Again),
        Error::Mdns(mdns_sd::Error::Again)
    ));
    assert!(matches!(Error::from(HostnameError), Error::Hostname(_)));
    assert!(matches!(
        Error::from(BoundedTextError::Nul),
        Error::ServiceInstanceName(BoundedTextError::Nul)
    ));
    let discovery = Error::from(discovery::Error::Empty("UMPEndpointName"));
    let cause = discovery.source().unwrap();
    assert_eq!(
        cause.to_string(),
        "the TXT value of UMPEndpointName is empty"
    );
}

/// The cause of `Error::Mdns` is reached as the library's own error through the `source` chain,
/// and that type is the one the crate re-exports as `mdns_sd`.
#[test]
fn the_mdns_source_downcasts_to_the_re_exported_librarys_error() {
    let error = Error::from(mdns_sd::Error::Msg("no interface".to_owned()));
    let cause = error
        .source()
        .unwrap()
        .downcast_ref::<crate::mdns_sd::Error>()
        .unwrap();
    assert_eq!(cause, &mdns_sd::Error::Msg("no interface".to_owned()));
    assert!(cause.source().is_none());
}
