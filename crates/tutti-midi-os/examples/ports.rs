//! Lists the MIDI ports of the computer, then prints each one that is plugged in or unplugged.
//!
//! `cargo run -p tutti-midi-os --example ports`

use std::sync::mpsc;
use std::time::Duration;

use tutti_midi_os::{Builder, Event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The crate's thread calls the hook when an event may be waiting; it only wakes this thread.
    let (wake, woken) = mpsc::sync_channel(1);
    let client = Builder::new()
        .notify(move || {
            let _ = wake.try_send(());
        })
        .open()?;

    loop {
        while let Some(event) = client.next_event() {
            match event {
                Event::Ready => {
                    println!("ports:");
                    for port in client.ports() {
                        println!(
                            "  {} ({:?}, {:?})",
                            port.name, port.direction, port.protocol
                        );
                    }
                }
                Event::Present(port) => println!("present: {} ({:?})", port.name, port.direction),
                Event::Gone(handle) => println!("gone: {}", u64::from(handle)),
                _ => {}
            }
        }
        if let Some(error) = client.error() {
            return Err(error.into());
        }
        // A second wakes this thread to look for an end of the client; the hook wakes it sooner.
        let _ = woken.recv_timeout(Duration::from_secs(1));
    }
}
