use super::*;

/// Every type whose documentation says `Send` and `Sync` is.
#[test]
fn the_types_documented_send_and_sync_are() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Client>();
    send_sync::<Input>();
    send_sync::<Output>();
    send_sync::<VirtualEndpoint>();
    send_sync::<Builder>();
    send_sync::<Port>();
    send_sync::<PortHandle>();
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
