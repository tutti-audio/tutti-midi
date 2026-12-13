//! Network MIDI 2.0 over the operating system: links over real UDP sockets, mDNS publication
//! and the operating system's random nonces.

mod block_on;
mod block_on_guard;
mod figures;
mod mdns;
mod nonce;
mod sim;
mod udp;
