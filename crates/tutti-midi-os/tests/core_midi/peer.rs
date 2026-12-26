//! The peer: another process with a Core MIDI client of its own, and one virtual endpoint.
//!
//! `--peer reader <name>` finds the source whose name contains `name` (waiting for it), prints `got
//! <hex words>` for each packet it receives and `ready <unique id>` once connected. `--peer writer
//! <name>` finds the destination the same way and sends the packet of each `send <hex words>` line.
//!
//! `--peer source <name> <1|2>` makes a virtual source in MIDI 1.0 or 2.0 and sends the UMP packet
//! of each `send <hex words>` line of its standard input, stamped now.
//! `--peer destination <name> <1|2>` makes a virtual destination and prints `got <hex words>` for
//! each packet it receives. Both print `ready` once the endpoint is made, and end at `quit` or when
//! standard input closes.

use std::io::{BufRead, Write};

use tutti_core_midi::{
    Client, HostTime, Input, Output, VirtualDestination, VirtualSource, destinations, sources,
};
use tutti_ump::Ump;
use tutti_ump::stream::Protocol;

/// The packet the hexadecimal words of `text` make.
fn packet(text: &str) -> Ump {
    let words: Vec<u32> = text
        .split_whitespace()
        .map(|word| u32::from_str_radix(word, 16).expect("a hexadecimal word"))
        .collect();
    Ump::from_words(&words).expect("a UMP packet")
}

fn protocol(text: &str) -> Protocol {
    match text {
        "1" => Protocol::Midi1,
        _ => Protocol::Midi2,
    }
}

/// Runs the peer for `args`: the kind of endpoint, its name and its protocol.
pub(crate) fn run(args: &[String]) {
    if let [kind, name] = args
        && (kind == "reader" || kind == "writer")
    {
        run_other_client(kind, name);
        return;
    }
    let [kind, name, protocol_text] = args else {
        panic!("the peer takes a kind, a name and a protocol");
    };
    let client = Client::new("tutti-midi-os-peer", |_| {}).expect("the peer's client");
    let protocol = protocol(protocol_text);
    let mut source = None;
    let _destination = match kind.as_str() {
        "source" => {
            source = Some(VirtualSource::new(client, name, protocol).expect("a virtual source"));
            None
        }
        _ => Some(
            VirtualDestination::new(client, name, protocol, |message| {
                let words: Vec<String> = message
                    .ump
                    .words()
                    .iter()
                    .map(|word| format!("{word:08x}"))
                    .collect();
                println!("got {}", words.join(" "));
                let _ = std::io::stdout().flush();
            })
            .expect("a virtual destination"),
        ),
    };
    println!("ready");
    let _ = std::io::stdout().flush();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("a line");
        if line == "quit" {
            break;
        }
        if let (Some(words), Some(source)) = (line.strip_prefix("send "), source.as_ref()) {
            source
                .send_at(HostTime::now(), &packet(words))
                .expect("a send");
        }
    }
}

/// A reader of the source, or a writer to the destination, whose name contains `name`.
fn run_other_client(kind: &str, name: &str) {
    let client = Client::new("tutti-midi-os-peer", |_| {}).expect("the peer's client");
    // A bound that only guards a hang: the endpoint is listed already when the peer starts.
    let guard = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let found = |text: Option<String>| text.is_some_and(|text| text.contains(name));
    if kind == "reader" {
        let source = loop {
            let source = sources()
                .into_iter()
                .find(|source| found(source.name()) || found(source.display_name()));
            if let Some(source) = source {
                break source;
            }
            assert!(std::time::Instant::now() < guard, "the source is listed");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let _input = Input::connect(
            client,
            "tutti-midi-os-peer in",
            Protocol::Midi2,
            &source,
            || (),
            |(), message| {
                let words: Vec<String> = message
                    .ump
                    .words()
                    .iter()
                    .map(|word| format!("{word:08x}"))
                    .collect();
                println!("got {}", words.join(" "));
                let _ = std::io::stdout().flush();
            },
        )
        .expect("an input");
        println!("ready {}", source.id().get());
        let _ = std::io::stdout().flush();
        for line in std::io::stdin().lock().lines() {
            if line.expect("a line") == "quit" {
                break;
            }
        }
        return;
    }
    let destination = loop {
        let destination = destinations()
            .into_iter()
            .find(|destination| found(destination.name()) || found(destination.display_name()));
        if let Some(destination) = destination {
            break destination;
        }
        assert!(
            std::time::Instant::now() < guard,
            "the destination is listed"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let mut output = Output::new(client, "tutti-midi-os-peer out").expect("an output");
    println!("ready {}", destination.id().get());
    let _ = std::io::stdout().flush();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("a line");
        if line == "quit" {
            break;
        }
        if let Some(words) = line.strip_prefix("send ") {
            output
                .send(&destination, Protocol::Midi2, &[packet(words)])
                .expect("a send");
        }
    }
}
