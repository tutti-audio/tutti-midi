//! The mDNS daemon's thread after a failed start. It reads the names of the process's threads, so
//! it is a test binary of its own: no other test's daemon is in the process. Linux names them in
//! `/proc`.
#![cfg(target_os = "linux")]

use std::time::Duration;

use tutti_network_midi::EndpointIdentity;
use tutti_network_midi_udp::Error;
use tutti_network_midi_udp::mdns::Advertisement;
use web_time::Instant;

/// Whether the process has a thread of the mDNS library's daemon.
fn has_a_daemon_thread() -> bool {
    std::fs::read_dir("/proc/self/task")
        .expect("the process's threads")
        .filter_map(|thread| std::fs::read_to_string(thread.ok()?.path().join("comm")).ok())
        .any(|name| name.trim_end() == "mDNS_daemon")
}

/// A hostname with a label past 63 octets is refused by the daemon's `register`, after the daemon
/// started: the daemon is stopped again.
#[test]
fn an_advertisement_the_daemon_refuses_leaves_no_daemon_running() {
    let identity = EndpointIdentity::new("Keys", "DEV-1").unwrap();
    let refused = Advertisement::new(&identity, &"h".repeat(64), &[], 5004);
    assert!(matches!(refused, Err(Error::Mdns(_))), "{refused:?}");
    // The thread ends just after the daemon reports that it stopped.
    let guard = Instant::now() + Duration::from_secs(30);
    while has_a_daemon_thread() {
        assert!(Instant::now() < guard, "the daemon is still running");
        std::thread::yield_now();
    }
}
