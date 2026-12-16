//! What the operating system reports of a UMP Endpoint: [`EndpointInfo`] and [`FunctionBlockInfo`].

use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::{self, Count};
use tutti_ump::midi1::device_inquiry::IdentityReply;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{ProductInstanceId, Protocol, UmpVersion};

/// What the operating system reports of a UMP Endpoint (M2-104 section 7.1).
///
/// The values are copied from the operating system as it reported them, including values the
/// specification reserves; this crate does not check them, so deciding what to believe is the
/// application's. A field the backend cannot report is `None` or empty.
///
/// `EndpointInfo` is `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// # fn main() -> Result<(), tutti_midi_os::Error> {
/// let client = tutti_midi_os::Client::open()?;
/// for port in client.ports() {
///     if let Some(endpoint) = &port.endpoint {
///         println!("{}: {} blocks", port.name, endpoint.blocks.len());
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct EndpointInfo {
    /// The Endpoint's name (section 7.1.4).
    pub name: Option<String>,
    /// The UMP version of the Endpoint Info Notification (section 7.1.2), or `None` where the
    /// operating system gives none (Core MIDI).
    pub version: Option<UmpVersion>,
    /// Whether the Function Blocks never change (Endpoint Info Notification, section 7.1.2).
    pub static_function_blocks: bool,
    /// How many Function Blocks it has (section 7.1.2).
    pub number_of_function_blocks: MaybeReserved<Count>,
    /// The protocols it supports (section 7.1.2), or `None` where the system gives none.
    pub protocols: Option<Protocols>,
    /// Whether it receives JR Timestamps (section 7.1.2).
    pub rx_jr: bool,
    /// Whether it transmits JR Timestamps (section 7.1.2).
    pub tx_jr: bool,
    /// The protocol in use, with a reserved value as the system gave it.
    pub protocol: Option<MaybeReserved<Protocol>>,
    /// The Device Identity (section 7.1.3).
    pub identity: Option<IdentityReply>,
    /// The Product Instance Id (section 7.1.5), or `None` where the system gives none or gives
    /// text that is not one (at most 42 ASCII characters).
    pub product_instance_id: Option<ProductInstanceId>,
    /// The Function Blocks (section 7.1.8), by number.
    pub blocks: Vec<FunctionBlockInfo>,
}

/// What the operating system reports of one Function Block of an [`EndpointInfo`]: its Function
/// Block Info Notification (M2-104 section 7.1.8) and its name (section 7.1.9).
///
/// `FunctionBlockInfo` is `Send` and `Sync`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FunctionBlockInfo {
    /// The Function Block Info Notification, with reserved values as the system gave them.
    pub info: function_block::Info,
    /// The block's name.
    pub name: Option<String>,
}
