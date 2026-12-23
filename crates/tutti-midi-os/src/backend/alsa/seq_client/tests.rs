use super::*;

/// An input is opened in the protocol in use.
#[test]
fn a_client_is_opened_in_the_protocol_of_its_port() {
    assert_eq!(version_for(Some(Protocol::Midi1)), MidiVersion::Midi1);
    assert_eq!(version_for(Some(Protocol::Midi2)), MidiVersion::Midi2);
    // None agreed: nothing is claimed, and the client takes what the kernel converts to.
    assert_eq!(version_for(None), MidiVersion::Midi1);
}

/// A client is not released until it is closed: the signal is given when it drops.
#[test]
fn the_signal_is_given_when_it_drops() {
    let one_shot = Arc::new(OneShot::<()>::default());
    assert!(
        one_shot.wait(std::time::Duration::from_millis(1)).is_none(),
        "not closed: the wait ends at its bound"
    );
    let signal = Arc::clone(&one_shot);
    drop(SignalOnDrop(Some(Box::new(move || signal.set(())))));
    assert!(one_shot.wait(std::time::Duration::ZERO).is_some());
}

/// The sequencer lists no client of the dropped `SeqClient` at the instant its signal is given: the
/// duplicated descriptors close before the client, so the kernel has let go by then. A descriptor
/// that outlived the signal would leave the client listed.
#[cfg(feature = "sequencer-tests")]
#[test]
fn the_client_is_gone_from_the_sequencer_when_the_signal_is_given() {
    use std::sync::Mutex as StdMutex;

    use tutti_alsa::Client;

    use super::super::announce::descriptors_of;
    use super::super::own::OwnClients;

    let name = format!("tmo-{}-seqclient", std::process::id());
    let own = OwnClients::default();
    for round in 0..200 {
        let client = Client::open(&name, MidiVersion::Midi1).expect("a client");
        let id = client.id();
        let named = name.clone();
        let queue = client.start_queue().expect("a queue");
        let descriptors = descriptors_of(&client).expect("descriptors");
        let listed_when_signalled = Arc::new(StdMutex::new(None));
        let record = Arc::clone(&listed_when_signalled);
        let looker = Client::open(&format!("{name}-looker"), MidiVersion::Midi1).expect("a looker");
        let seq = SeqClient::signalling(client, queue, own.add(id), descriptors, move || {
            let listed = looker
                .clients()
                .expect("the client query")
                .map(|client| client.expect("a client"))
                // By name: another test's client may be given the number this one frees.
                .any(|listed| listed.name == named);
            *record.lock().unwrap() = Some(listed);
        });
        drop(seq);
        assert_eq!(
            *listed_when_signalled.lock().unwrap(),
            Some(false),
            "round {round}: the client was still listed when the signal was given"
        );
    }
}
