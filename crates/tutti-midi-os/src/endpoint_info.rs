//! What the operating system reports of a UMP Endpoint: [`EndpointInfo`].

use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::{Count, FunctionBlockInfo};
use tutti_ump::midi1::device_inquiry::IdentityReply;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{ProductInstanceId, Protocol, UmpVersion};

/// What the system reports about a MIDI 2.0 device behind a port.
///
/// MIDI 2.0 calls the device a *UMP Endpoint* (M2-104 section 7.1). It is divided into *Function
/// Blocks*, such as the keyboard part and the drum-pad part of one instrument.
///
/// The values are copied as the system gave them, including ones the specification reserves. This
/// crate does not check them, so your application decides what to believe. A field the backend
/// cannot report is `None` or empty.
///
/// # Platform-specific behavior
///
/// WinMM and web browsers report no endpoint. On macOS the system does the MIDI 2.0 discovery,
/// and this is what it found.
///
/// # Examples
///
/// ```no_run
/// # fn demo(client: &tutti_midi_os::Client) {
/// for port in client.ports() {
///     if let Some(endpoint) = &port.endpoint {
///         println!("{}: {} blocks", port.name, endpoint.blocks.len());
///     }
/// }
/// # }
/// ```
///
/// `EndpointInfo` is `Send` and `Sync`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct EndpointInfo {
    /// The Endpoint's name (section 7.1.4).
    pub name: Option<String>,
    /// The UMP version of the Endpoint Info Notification (section 7.1.2), or `None` where the
    /// operating system gives none (Core MIDI).
    pub version: Option<UmpVersion>,
    /// Whether the Function Blocks never change (Endpoint Info Notification, section 7.1.2).
    pub has_static_function_blocks: bool,
    /// How many Function Blocks it has (section 7.1.2).
    pub number_of_function_blocks: MaybeReserved<Count>,
    /// The protocols it supports (section 7.1.2), or `None` where the system gives none.
    pub protocols: Option<Protocols>,
    /// Whether it receives JR Timestamps (section 7.1.2).
    pub can_receive_jr_timestamps: bool,
    /// Whether it transmits JR Timestamps (section 7.1.2).
    pub can_transmit_jr_timestamps: bool,
    /// The protocol in use, with a reserved value as the system gave it.
    pub protocol: Option<MaybeReserved<Protocol>>,
    /// The Device Identity (section 7.1.3).
    pub identity: Option<IdentityReply>,
    /// The Product Instance Id (section 7.1.5), or `None` where the system gives none or gives
    /// text that is not one (at most 42 ASCII characters).
    pub product_instance_id: Option<ProductInstanceId>,
    /// The Function Blocks (Function Block Info Notification, section 7.1.8, and name, section
    /// 7.1.9), by number.
    pub blocks: Vec<FunctionBlockInfo>,
}
