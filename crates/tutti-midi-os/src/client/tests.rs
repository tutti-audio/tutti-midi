use super::*;

/// Every type whose documentation says `Send` and `Sync` is.
#[test]
fn the_types_documented_send_and_sync_are() {
    fn send_sync<T: Send + Sync>() {}
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    send_sync::<Client>();
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    send_sync::<Input>();
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    send_sync::<Output>();
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    send_sync::<crate::virtual_endpoint::Sender>();
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    send_sync::<crate::virtual_endpoint::Receiver>();
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    send_sync::<Builder>();
    send_sync::<Port>();
    send_sync::<PortId>();
    send_sync::<PortDirection>();
    send_sync::<Event>();
    send_sync::<crate::Arrival>();
    send_sync::<crate::EndpointInfo>();
    send_sync::<crate::FunctionBlockInfo>();
    send_sync::<crate::OsPortIdentity>();
    send_sync::<crate::WinMmPort>();
    send_sync::<Error>();
    send_sync::<crate::Unavailable>();
}

/// On the web a browser's MIDI objects cannot cross threads: the client and its handles are neither
/// `Send` nor `Sync`, as their documentation says. The assertion does not compile if one is: a
/// bound that two blanket impls satisfy at once is ambiguous.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
#[test]
fn the_client_and_its_handles_are_not_send_or_sync_on_the_web() {
    trait AmbiguousIfSend<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}
    trait AmbiguousIfSync<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSync<()> for T {}
    impl<T: ?Sized + Sync> AmbiguousIfSync<u8> for T {}
    <Client as AmbiguousIfSend<_>>::check();
    <Builder as AmbiguousIfSend<_>>::check();
    <Client as AmbiguousIfSync<_>>::check();
    <Input as AmbiguousIfSend<_>>::check();
    <Output as AmbiguousIfSend<_>>::check();
    <VirtualEndpoint as AmbiguousIfSend<_>>::check();
    <crate::virtual_endpoint::Sender as AmbiguousIfSend<_>>::check();
    <crate::virtual_endpoint::Receiver as AmbiguousIfSend<_>>::check();
}

/// A virtual Endpoint is a main-thread object, so it is neither `Send` nor `Sync` on any target: a
/// bound that two blanket impls satisfy at once is ambiguous, so this does not compile if it is
/// either.
#[test]
fn a_virtual_endpoint_is_neither_send_nor_sync() {
    trait AmbiguousIfSend<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}
    trait AmbiguousIfSync<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSync<()> for T {}
    impl<T: ?Sized + Sync> AmbiguousIfSync<u8> for T {}
    <VirtualEndpoint as AmbiguousIfSend<_>>::check();
    <VirtualEndpoint as AmbiguousIfSync<_>>::check();
}
