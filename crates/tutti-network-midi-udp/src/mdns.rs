//! Publishes and finds Network MIDI 2.0 Hosts on the local network with DNS-SD over mDNS
//! (M2-124 4), so a Client does not need to be told a Host's address.
//!
//! An [`Advertisement`] makes your Host visible; a [`Browser`] reports the Hosts others advertise
//! as [`HostEvent`]s. What the records contain (service type, TXT keys, name and lifetime) is
//! defined by `tutti-network-midi`; this module hands them to the `mdns-sd` crate and reads them
//! back.
//!
//! # Examples
//!
//! ```no_run
//! use tutti_network_midi_udp::mdns::{Browser, HostEvent};
//!
//! let browser = Browser::new()?;
//! // Hosts arrive as they answer; read what has arrived so far without waiting.
//! for event in browser.pending() {
//!     if let HostEvent::Found(host) = event {
//!         println!("{:?} at {:?}", host.identity, host.addresses);
//!     }
//! }
//! # Ok::<(), tutti_network_midi_udp::mdns::MdnsError>(())
//! ```

use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;

use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent, ServiceInfo};
use tutti_network_midi::discovery::{
    HostnameError, SERVICE_TYPE, TTL, local_hostname, read_txt, service_instance_name,
    txt_properties,
};
use tutti_network_midi::{EndpointIdentity, discovery};
use tutti_ump::unicode::BoundedTextError;

/// Why finding or publishing a Host over mDNS failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MdnsError {
    /// The mDNS library reported an error, for example it could not open a network socket. The
    /// source says why.
    #[error("the mDNS daemon failed")]
    Mdns(#[from] mdns_sd::Error),
    /// The host name cannot be used in a DNS record, for example it is not ASCII.
    #[error("the mDNS hostname is not publishable")]
    Hostname(#[from] HostnameError),
    /// The TXT record is missing a key or has an invalid value, so it does not describe a Host.
    #[error("the TXT record is not a Host's identity")]
    Discovery(#[from] discovery::Error),
    /// The Host's service instance name is longer than a DNS label allows (63 bytes).
    #[error("the service instance name is not a DNS label")]
    ServiceInstanceName(#[from] BoundedTextError),
    /// The service was found but lists no IP address to connect to.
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
    let ttl = u32::try_from(TTL.as_secs()).expect("the service TTL is one minute");
    let instance = service_instance_name(identity)?;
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

/// Makes a Host discoverable on the local network for as long as the value exists.
///
/// Dropping it withdraws the advertisement. The records follow M2-124 section 4: the PTR and SRV
/// under [`SERVICE_TYPE`], the TXT keys of [`txt_properties`] and the A and AAAA records of the
/// addresses given. Each record is valid for one minute, so if the program ends without dropping
/// the advertisement other devices forget the Host within a minute.
pub struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advertisement {
    /// Advertises the Host described by `identity`, which listens on `port`.
    ///
    /// `hostname` is the mDNS name it is published under. `addresses` are the IP addresses to
    /// publish; if the slice is empty, every address of this computer is published and kept up to
    /// date as the addresses change.
    ///
    /// # Errors
    ///
    /// [`MdnsError::Hostname`] for a hostname that is not ASCII (a DNS name of the SRV record),
    /// [`MdnsError::ServiceInstanceName`] when the identity's service instance
    /// name is longer than a DNS label, and
    /// [`MdnsError::Mdns`] when the daemon cannot start or publish.
    pub fn new(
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

/// A Host discovered on the network: who it is and where to reach it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundHost {
    /// The mDNS name of the service. A later [`HostEvent::Removed`] carries the same name; use it
    /// to match them.
    pub fullname: String,
    /// The Host's Endpoint Name and Product Instance Id, read from its TXT record.
    pub identity: EndpointIdentity,
    /// The socket addresses (IP address and port) to which you can send an Invitation, sorted.
    pub addresses: Vec<SocketAddr>,
}

impl FoundHost {
    /// Builds a `FoundHost` from a service the `mdns-sd` library has resolved.
    ///
    /// # Errors
    ///
    /// Returns [`MdnsError::Discovery`] if a TXT key is missing or invalid and
    /// [`MdnsError::NoAddress`] if the service lists no address.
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

/// What a [`Browser`] found out about the Hosts on the network.
#[derive(Debug)]
pub enum HostEvent {
    /// A Host appeared, or its record changed.
    Found(FoundHost),
    /// A Host went away.
    Removed {
        /// The service instance's full name, as in [`FoundHost::fullname`].
        fullname: String,
    },
    /// A service of the Network MIDI 2.0 type whose records do not describe a Host.
    Refused {
        /// The service instance's full name.
        fullname: String,
        /// What is wrong.
        error: MdnsError,
    },
}

/// Searches the local network for Network MIDI 2.0 Hosts for as long as the value exists.
///
/// It is a [`Stream`] of [`HostEvent`]s: `Found` when a Host appears or changes, `Removed` when
/// it goes away. The stream ends (it returns `None`, and keeps returning `None`) if the mDNS
/// service stops. Each event is delivered once, either through the stream or through
/// [`pending`](Self::pending), not both.
pub struct Browser {
    daemon: ServiceDaemon,
    /// The same channel the stream reads, for [`pending`](Self::pending).
    events: mdns_sd::Receiver<ServiceEvent>,
    stream: Pin<Box<dyn Stream<Item = ServiceEvent> + Send>>,
}

impl Browser {
    /// Starts searching. Events arrive as Hosts answer.
    ///
    /// # Errors
    ///
    /// [`MdnsError::Mdns`] when the daemon cannot start.
    pub fn new() -> Result<Self, MdnsError> {
        let daemon = ServiceDaemon::new()?;
        let events = daemon.browse(SERVICE_TYPE)?;
        let stream = Box::pin(events.clone().into_stream());
        Ok(Self {
            daemon,
            events,
            stream,
        })
    }

    /// Returns an iterator over the Host events that have arrived and not yet been read, oldest
    /// first, removing each as it is yielded. It never waits.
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

/// An iterator over the Host events a [`Browser`] has received and not yet delivered, returned by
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
