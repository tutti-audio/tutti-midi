//! Finding Hosts on the network (M2-124 section 4): DNS-SD over mDNS, by the
//! `mdns-sd` crate.
//!
//! [`Advertisement`] publishes a Host; [`Browser`] reports the Hosts that
//! others publish. The records' contents (service type, TXT keys, host name, TTL) are
//! `tutti-midi-network`'s; this module hands them to the `mdns-sd` crate and reads them back.

use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;

use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent, ServiceInfo};
use tutti_network_midi::{
    DiscoveryError, EndpointIdentity, HostnameError, SERVICE_TTL, SERVICE_TYPE, instance_name,
    local_hostname, read_txt, txt_properties,
};
use tutti_ump::unicode::BoundedTextError;

/// Why finding or publishing a Host over mDNS fails.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MdnsError {
    /// The mDNS daemon failed.
    #[error("the mDNS daemon failed")]
    Mdns(#[from] mdns_sd::Error),
    /// The mDNS hostname is not one a Host publishes.
    #[error("the mDNS hostname is not publishable")]
    Hostname(#[from] HostnameError),
    /// The TXT values are not a Host's identity.
    #[error("the TXT record is not a Host's identity")]
    Discovery(#[from] DiscoveryError),
    /// The service instance name of the Host does not fit a DNS label.
    #[error("the service instance name is not a DNS label")]
    InstanceName(#[from] BoundedTextError),
    /// The service resolved with no address.
    #[error("the service has no address")]
    NoAddress,
}

/// The service record of the Host `identity`: the PTR, SRV and TXT records,
/// and the A and AAAA records of `addresses`, or of every address of the
/// machine when none is given.
fn service_info(
    identity: &EndpointIdentity,
    hostname: &str,
    addresses: &[IpAddr],
    port: u16,
) -> Result<ServiceInfo, MdnsError> {
    let host = local_hostname(hostname)?;
    let ttl = u32::try_from(SERVICE_TTL.as_secs()).expect("the service TTL is one minute");
    let instance = instance_name(identity)?;
    let mut info = ServiceInfo::new(
        SERVICE_TYPE,
        instance.as_str(),
        &host,
        addresses,
        port,
        &txt_properties(identity)[..],
    )?;
    info.set_host_ttl(ttl)?;
    info.set_other_ttl(ttl)?;
    Ok(if addresses.is_empty() {
        info.enable_addr_auto()
    } else {
        info
    })
}

/// A Host published on the network, until dropped.
///
/// The records follow M2-124 section 4: the PTR and SRV under
/// [`SERVICE_TYPE`], the TXT keys of [`txt_properties`] and the A and AAAA
/// records of the addresses given. Every record carries a TTL of one minute,
/// so a Host that vanishes without unpublishing is forgotten by its
/// neighbours within it.
pub struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advertisement {
    /// Publishes the Host `identity`, listening on `port` at `addresses`
    /// under the mDNS name `hostname`. No addresses publishes every address
    /// of the machine and follows their changes.
    ///
    /// # Errors
    ///
    /// [`MdnsError::Hostname`] for a hostname that is not ASCII (a DNS name of the SRV record),
    /// [`MdnsError::InstanceName`] when the identity's service instance
    /// name is longer than a DNS label, and
    /// [`MdnsError::Mdns`] when the daemon cannot start or publish.
    pub fn start(
        identity: &EndpointIdentity,
        hostname: &str,
        addresses: &[IpAddr],
        port: u16,
    ) -> Result<Self, MdnsError> {
        let info = service_info(identity, hostname, addresses, port)?;
        let daemon = ServiceDaemon::new()?;
        let fullname = info.get_fullname().to_owned();
        daemon.register(info)?;
        Ok(Self { daemon, fullname })
    }
}

impl std::fmt::Debug for Advertisement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Advertisement")
            .field("fullname", &self.fullname)
            .finish_non_exhaustive()
    }
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        // Unpublish so neighbours drop the entry now, then stop the daemon. A
        // daemon that is already gone has nothing left to tell.
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// A Host found on the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundHost {
    /// The service instance's full name; the key to match a later removal.
    pub fullname: String,
    /// The Host's UMP Endpoint Name and Product Instance Id, from its TXT
    /// record.
    pub identity: EndpointIdentity,
    /// Where to send the Invitation: each address with the Host's port.
    pub addresses: Vec<SocketAddr>,
}

impl FoundHost {
    /// Reads a resolved service as a Host.
    ///
    /// # Errors
    ///
    /// A [`MdnsError`] for a missing or invalid TXT key, or no address.
    pub fn from_service(service: &ResolvedService) -> Result<Self, MdnsError> {
        let identity = read_txt(|key| service.get_property_val(key).flatten())?;
        let mut addresses: Vec<SocketAddr> = service
            .get_addresses()
            .iter()
            .map(|ip| SocketAddr::new(ip.to_ip_addr(), service.get_port()))
            .collect();
        if addresses.is_empty() {
            return Err(MdnsError::NoAddress);
        }
        addresses.sort();
        Ok(Self {
            fullname: service.get_fullname().to_owned(),
            identity,
            addresses,
        })
    }
}

/// What a [`Browser`] saw.
#[derive(Debug)]
pub enum HostEvent {
    /// A Host appeared, or its record changed.
    Found(FoundHost),
    /// A Host went away.
    Removed {
        /// The service instance's full name, as in [`FoundHost::fullname`].
        fullname: String,
    },
    /// A service of the right type whose records do not describe a Host.
    Refused {
        /// The service instance's full name.
        fullname: String,
        /// What is wrong.
        error: MdnsError,
    },
}

/// A search for Hosts, until dropped.
///
/// A [`Stream`] of [`HostEvent`]s, fed by the mDNS daemon's thread, which wakes
/// it when a Host appears, changes or goes. It ends, with `None` and then `None`
/// again, when the daemon stops. An event taken by [`pending`](Self::pending) is
/// not seen by the stream, and the reverse.
pub struct Browser {
    daemon: ServiceDaemon,
    /// The same channel the stream reads, for [`pending`](Self::pending).
    events: mdns_sd::Receiver<ServiceEvent>,
    stream: Pin<Box<dyn Stream<Item = ServiceEvent> + Send>>,
}

impl Browser {
    /// Starts looking for Hosts.
    ///
    /// # Errors
    ///
    /// [`MdnsError::Mdns`] when the daemon cannot start.
    pub fn start() -> Result<Self, MdnsError> {
        let daemon = ServiceDaemon::new()?;
        let events = daemon.browse(SERVICE_TYPE)?;
        let stream = Box::pin(events.clone().into_stream());
        Ok(Self {
            daemon,
            events,
            stream,
        })
    }

    /// The Host events that have arrived and not been taken, oldest first,
    /// taking each as it is iterated. Never waits.
    pub fn pending(&self) -> PendingHosts<'_> {
        PendingHosts { browser: self }
    }
}

impl Stream for Browser {
    type Item = HostEvent;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<HostEvent>> {
        poll_hosts(&mut self.get_mut().stream, cx)
    }
}

/// The Host events of a [`Browser`] that have arrived and not been taken:
/// [`Browser::pending`].
#[derive(Debug)]
pub struct PendingHosts<'a> {
    browser: &'a Browser,
}

impl Iterator for PendingHosts<'_> {
    type Item = HostEvent;

    fn next(&mut self) -> Option<HostEvent> {
        while let Ok(event) = self.browser.events.try_recv() {
            if let Some(host) = host_event(event) {
                return Some(host);
            }
        }
        None
    }
}

/// The next Host event of the daemon's `events`, skipping the ones that name no
/// Host; `None` once they have ended.
fn poll_hosts<S: Stream<Item = ServiceEvent> + Unpin + ?Sized>(
    events: &mut S,
    cx: &mut Context<'_>,
) -> Poll<Option<HostEvent>> {
    loop {
        match Pin::new(&mut *events).poll_next(cx) {
            Poll::Ready(Some(event)) => {
                if let Some(host) = host_event(event) {
                    return Poll::Ready(Some(host));
                }
            }
            Poll::Ready(None) => return Poll::Ready(None),
            Poll::Pending => return Poll::Pending,
        }
    }
}

/// What a daemon event says about Hosts: `None` for the ones that say nothing
/// of them (a search starting or stopping, a service seen but not yet resolved).
fn host_event(event: ServiceEvent) -> Option<HostEvent> {
    match event {
        ServiceEvent::ServiceResolved(service) => Some(match FoundHost::from_service(&service) {
            Ok(host) => HostEvent::Found(host),
            Err(error) => HostEvent::Refused {
                fullname: service.get_fullname().to_owned(),
                error,
            },
        }),
        ServiceEvent::ServiceRemoved(_, fullname) => Some(HostEvent::Removed { fullname }),
        _ => None,
    }
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser").finish_non_exhaustive()
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests;
