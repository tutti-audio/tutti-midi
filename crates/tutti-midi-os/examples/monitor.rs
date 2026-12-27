//! Prints what a MIDI keyboard or other input sends, as it arrives.
//!
//! Give the port's name, or nothing to take the first input:
//!
//! `cargo run -p tutti-midi-os --example monitor -- "Keystep: Keystep MIDI 1"`

use std::sync::mpsc;
use std::time::Duration;

use tutti_midi_os::{Builder, Event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let requested_name = std::env::args().nth(1);
    let (event_sender, event_receiver) = mpsc::sync_channel(1);
    let client = Builder::new()
        .notify(move || {
            let _ = event_sender.try_send(());
        })
        .open()?;

    // The first listing is complete at `Ready`; the ports are listed by then.
    'first_listing: loop {
        while let Some(event) = client.next_event() {
            if matches!(event, Event::Ready) {
                break 'first_listing;
            }
        }
        event_receiver.recv_timeout(Duration::from_secs(10))?;
    }

    let port = client
        .ports()
        .into_iter()
        .filter(|port| port.direction.is_input())
        .find(|port| {
            requested_name
                .as_ref()
                .is_none_or(|name| &port.name == name)
        })
        .ok_or("no such input port")?;
    println!("reading {} ({:?})", port.name, port.protocol);
    let input = client.open_input(&port)?;

    loop {
        while let Some(arrival) = input.next_event() {
            println!(
                "{:>12} us  {:08x?}",
                arrival.arrived_at.as_micros(),
                arrival.ump.words()
            );
        }
        if let Some(error) = input.error() {
            return Err(error.into());
        }
        let _ = event_receiver.recv_timeout(Duration::from_secs(1));
    }
}
