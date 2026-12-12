//! Describing Hosts on the network (M2-124 section 4): the DNS-SD service type, the TXT keys and
//! the service instance name. Publishing and finding them over mDNS is `tutti-midi-network-udp`'s.

use tutti_ump::stream::{InstanceIdError, NameError};

use crate::EndpointIdentity;

/// The service type a Host is published under.
pub const SERVICE_TYPE: &str = "_midi2._udp.local.";

/// The TXT key that holds the UMP Endpoint Name.
pub const KEY_ENDPOINT_NAME: &str = "UMPEndpointName";

/// The TXT key that holds the Product Instance Id.
pub const KEY_PRODUCT_INSTANCE_ID: &str = "ProductInstanceId";

/// The most octets a DNS label, and so a service instance name, holds
/// (RFC 1035 section 2.3.4; RFC 6763 section 4.1.1).
const LABEL_MAX: usize = 63;

/// Why the values of a TXT record are not a Host's identity.
#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    /// The Endpoint Name in the TXT record is not a valid name.
    #[error("the UMPEndpointName is invalid")]
    EndpointName(#[source] NameError),
    /// The Product Instance Id in the TXT record is not a valid Id.
    #[error("the ProductInstanceId is invalid")]
    InstanceId(#[source] InstanceIdError),
    /// A TXT value is empty, which M2-124 section 4.4 does not allow.
    #[error("the TXT value of {0} is empty")]
    Empty(&'static str),
}

/// The TXT key and value pairs a Host publishes for `identity`.
#[must_use]
pub fn txt_properties(identity: &EndpointIdentity) -> [(&'static str, String); 2] {
    [
        (KEY_ENDPOINT_NAME, identity.name().as_str().to_owned()),
        (
            KEY_PRODUCT_INSTANCE_ID,
            identity.instance_id().as_str().to_owned(),
        ),
    ]
}

/// A DNS-SD service instance name: one DNS label of 1 to 63 octets of UTF-8
/// (RFC 6763 section 4.1.1, RFC 1035 section 2.3.4).
///
/// It is range-checked like the unit types (`new` refuses, never clamps), written
/// by hand because `#[derive(Unit)]` takes a `Copy` raw and a `String` is not one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InstanceName(String);

/// Why a string is not an [`InstanceName`]: its length in octets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a service instance name is 1 to 63 octets, not {octets}")]
pub struct InstanceNameError {
    /// The refused length, in octets of UTF-8.
    pub octets: usize,
}

impl InstanceName {
    /// The name `name`, or `None` when it is empty or longer than 63 octets.
    #[must_use]
    pub fn new(name: String) -> Option<Self> {
        (1..=LABEL_MAX).contains(&name.len()).then_some(Self(name))
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name, as an owned string.
    #[must_use]
    pub fn get(self) -> String {
        self.0
    }
}

impl TryFrom<String> for InstanceName {
    type Error = InstanceNameError;

    fn try_from(name: String) -> Result<Self, InstanceNameError> {
        let octets = name.len();
        Self::new(name).ok_or(InstanceNameError { octets })
    }
}

impl From<InstanceName> for String {
    fn from(name: InstanceName) -> Self {
        name.0
    }
}

impl std::fmt::Display for InstanceName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The service instance name for `identity`: its Product Instance Id, a dash
/// and its name.
///
/// # Errors
///
/// [`InstanceNameError`] when that is longer than 63 octets: a name is never
/// cut to fit.
pub fn instance_name(identity: &EndpointIdentity) -> Result<InstanceName, InstanceNameError> {
    format!("{}-{}", identity.instance_id(), identity.name()).try_into()
}

/// The identity a TXT record's Endpoint Name and Product Instance Id values
/// name: both are valid and neither is empty (M2-124 section 4.4).
///
/// # Errors
///
/// [`DiscoveryError::EndpointName`] or [`DiscoveryError::InstanceId`] for a
/// value that is not valid text, and [`DiscoveryError::Empty`] for an empty
/// one.
pub fn identity_from_txt(name: &str, id: &str) -> Result<EndpointIdentity, DiscoveryError> {
    let name = name.parse().map_err(DiscoveryError::EndpointName)?;
    let id = id.parse().map_err(DiscoveryError::InstanceId)?;
    EndpointIdentity::new(name, id).ok_or_else(|| {
        DiscoveryError::Empty(if name.is_empty() {
            KEY_ENDPOINT_NAME
        } else {
            KEY_PRODUCT_INSTANCE_ID
        })
    })
}
