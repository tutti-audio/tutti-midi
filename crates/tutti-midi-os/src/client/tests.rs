use super::*;

/// `Client`, the handles and what they share are shared between threads.
#[test]
fn the_client_and_its_handles_are_send_and_sync() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Client>();
    send_sync::<Input>();
    send_sync::<Output>();
    send_sync::<Builder>();
    send_sync::<Port>();
    send_sync::<Event>();
    send_sync::<crate::Arrival>();
    send_sync::<crate::EndpointInfo>();
    send_sync::<Error>();
}

/// `VirtualEndpoint` is `Send` and `Sync` off macOS.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_published_endpoint_is_send_and_sync() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<VirtualEndpoint>();
}
