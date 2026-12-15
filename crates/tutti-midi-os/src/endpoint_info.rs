//! What the operating system reports of a UMP Endpoint: [`EndpointInfo`] and [`FunctionBlockInfo`].

use tutti_ump::function_block;
use tutti_ump::midi1::device_inquiry::IdentityReply;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{self, ProductInstanceId, Protocol};

/// What the operating system reports of a UMP Endpoint (M2-104 section 7.1), unchecked.
///
/// The values are as the operating system gave them, with reserved values kept: reading them
/// leniently, and deciding what to believe, is the application's. A field the backend does not
/// have is `None` or empty.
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
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EndpointInfo {
    /// The Endpoint's name (section 7.1.4).
    pub name: Option<String>,
    /// The Endpoint Info Notification (section 7.1.2): the UMP version, whether its blocks are
    /// static, how many it has, the protocols it supports and its JR Timestamp directions.
    pub info: stream::EndpointInfo,
    /// The protocol in use, with a reserved value kept as read.
    pub protocol: Option<MaybeReserved<Protocol>>,
    /// The Device Identity (section 7.1.3).
    pub identity: Option<IdentityReply>,
    /// The Product Instance Id (section 7.1.5).
    pub product_instance_id: Option<ProductInstanceId>,
    /// The Function Blocks (section 7.1.8), by number.
    pub blocks: Vec<FunctionBlockInfo>,
}

/// What the operating system reports of one Function Block of an [`EndpointInfo`]: its Function
/// Block Info Notification (M2-104 section 7.1.8) and its name (section 7.1.9).
///
/// `FunctionBlockInfo` is `Send` and `Sync`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionBlockInfo {
    /// The Function Block Info Notification, with reserved values kept.
    pub info: function_block::Info,
    /// The block's name.
    pub name: Option<String>,
}
