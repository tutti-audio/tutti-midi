//! Finding Hosts on the network (M2-124 section 4): DNS-SD over mDNS, by the
//! `mdns-sd` crate.
//!
//! [`Advertisement`] publishes a Host; [`Browser`] reports the Hosts that
//! others publish. [`txt_properties`] and [`FoundHost::from_service`] are the
//! one place the TXT keys are written and read.

use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;

use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent, ServiceInfo};
use tutti_midi_network::{
    DiscoveryError, EndpointIdentity, InstanceNameError, KEY_ENDPOINT_NAME,
    KEY_PRODUCT_INSTANCE_ID, SERVICE_TYPE, identity_from_txt, instance_name, txt_properties,
};

/// Why finding or publishing a Host over mDNS fails.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MdnsError {
    /// The mDNS daemon failed.
    #[error("the mDNS daemon failed")]
    Mdns(#[from] mdns_sd::Error),
    /// The mDNS hostname is not ASCII.
    #[error("the mDNS hostname must be ASCII")]
    Hostname,
    /// A TXT key the specification requires is missing.
    #[error("the TXT record has no {0} key")]
    MissingKey(&'static str),
    /// A TXT value is not UTF-8.
    #[error("the TXT value of {key} is not UTF-8")]
    Utf8 {
        /// The TXT key.
        key: &'static str,
        /// What is wrong with the bytes.
        #[source]
        source: std::str::Utf8Error,
    },
    /// The TXT values are not a Host's identity.
    #[error("the TXT record is not a Host's identity")]
    Txt(#[from] DiscoveryError),
    /// The service instance name of the Host does not fit a DNS label.
    #[error("the service instance name is not a DNS label")]
    InstanceName(#[from] InstanceNameError),
    /// The service resolved with no address.
    #[error("the service has no address")]
    NoAddress,
}

fn local_hostname(hostname: &str) -> Result<String, MdnsError> {
    if !hostname.is_ascii() {
        return Err(MdnsError::Hostname);
    }
    let bare = hostname.trim_end_matches('.');
    let bare = bare.strip_suffix(".local").unwrap_or(bare);
    Ok(format!("{bare}.local."))
}

/// The TTL of every record a Host publishes, in seconds: M2-124 section 4.6
/// recommends a service TTL of one minute or less. A bare `u32` because a DNS
/// TTL is `u32` seconds on the `mdns-sd` and wire boundary.
const SERVICE_TTL_SECONDS: u32 = 60;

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
    let instance = instance_name(identity)?;
    let mut info = ServiceInfo::new(
        SERVICE_TYPE,
        instance.as_str(),
        &host,
        addresses,
        port,
        &txt_properties(identity)[..],
    )?;
    info.set_host_ttl(SERVICE_TTL_SECONDS)?;
    info.set_other_ttl(SERVICE_TTL_SECONDS)?;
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
    /// [`MdnsError::Hostname`] for a hostname that is not ASCII,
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
        let name = txt_text(service, KEY_ENDPOINT_NAME)?;
        let id = txt_text(service, KEY_PRODUCT_INSTANCE_ID)?;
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
            identity: identity_from_txt(name, id)?,
            addresses,
        })
    }
}

fn txt_text<'a>(service: &'a ResolvedService, key: &'static str) -> Result<&'a str, MdnsError> {
    let value = service
        .get_property_val(key)
        .flatten()
        .ok_or(MdnsError::MissingKey(key))?;
    std::str::from_utf8(value).map_err(|source| MdnsError::Utf8 { key, source })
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
mod tests {
    use super::*;
    use futures_lite::StreamExt;

    fn browsing(events: Vec<ServiceEvent>) -> impl Stream<Item = HostEvent> {
        futures_lite::stream::poll_fn({
            let mut events = futures_lite::stream::iter(events);
            move |cx| poll_hosts(&mut events, cx)
        })
    }

    /// Events that name no Host are skipped, and once the daemon's events have
    /// ended the stream answers `None` every time after.
    #[test]
    fn a_browse_skips_events_naming_no_host_and_ends_with_none_for_good() {
        let mut hosts = Box::pin(browsing(vec![
            ServiceEvent::SearchStarted(SERVICE_TYPE.to_owned()),
            ServiceEvent::ServiceRemoved(
                SERVICE_TYPE.to_owned(),
                "Keys._midi2._udp.local.".to_owned(),
            ),
        ]));
        let first = futures_lite::future::block_on(hosts.next());
        assert!(
            matches!(first, Some(HostEvent::Removed { fullname }) if fullname == "Keys._midi2._udp.local.")
        );
        assert!(futures_lite::future::block_on(hosts.next()).is_none());
        assert!(futures_lite::future::block_on(hosts.next()).is_none());
    }

    /// A removal is the Host's full name; a search that starts says nothing of any Host.
    #[test]
    fn a_removal_names_the_host_and_a_search_start_names_none() {
        let removed = ServiceEvent::ServiceRemoved(
            SERVICE_TYPE.to_owned(),
            "Keys._midi2._udp.local.".to_owned(),
        );
        assert!(matches!(
            host_event(removed),
            Some(HostEvent::Removed { fullname }) if fullname == "Keys._midi2._udp.local."
        ));
        assert!(host_event(ServiceEvent::SearchStarted(SERVICE_TYPE.to_owned())).is_none());
        assert!(host_event(ServiceEvent::SearchStopped(SERVICE_TYPE.to_owned())).is_none());
    }

    fn identity(name: &str, id: &str) -> EndpointIdentity {
        identity_from_txt(name, id).unwrap()
    }

    /// Spec: m2-124/3.1#5
    #[test]
    fn a_host_publishes_each_address_it_is_given_or_every_address_of_the_machine() {
        let v4: IpAddr = "192.0.2.7".parse().unwrap();
        let v6: IpAddr = "2001:db8::1".parse().unwrap();
        let given = service_info(&identity("Keys", "DEV-1"), "keys", &[v4, v6], 5004).unwrap();
        assert_eq!(given.get_addresses(), &[v4, v6].into());
        assert!(!given.is_addr_auto());
        let none = service_info(&identity("Keys", "DEV-1"), "keys", &[], 5004).unwrap();
        assert!(none.get_addresses().is_empty());
        assert!(none.is_addr_auto(), "no address given: the machine's own");
    }

    /// Spec: m2-124/3.2#3
    #[test]
    fn the_srv_record_holds_the_port_the_host_listens_on() {
        let info = service_info(&identity("Keys", "DEV-1"), "keys", &[], 5004).unwrap();
        assert_eq!(info.get_port(), 5004);
        assert_eq!(info.get_hostname(), "keys.local.");
    }

    /// Spec: m2-124/4.2#2
    #[test]
    fn hosts_of_one_hostname_have_distinct_service_instance_names() {
        let fullname = |name: &str, id: &str| {
            service_info(&identity(name, id), "workbench", &[], 5004)
                .unwrap()
                .get_fullname()
                .to_owned()
        };
        let keys = fullname("Keys", "DEV-1");
        let synth = fullname("Synth", "DEV-1");
        let other_device = fullname("Keys", "DEV-2");
        assert_eq!(keys, "DEV-1-Keys._midi2._udp.local.");
        assert!(keys != synth && keys != other_device && synth != other_device);
    }

    /// Spec: m2-124/4.3#1
    #[test]
    fn a_hostname_is_published_in_the_local_domain_however_it_was_given() {
        for given in ["synth", "synth.", "synth.local", "synth.local."] {
            assert_eq!(local_hostname(given).unwrap(), "synth.local.", "{given}");
        }
        assert!(matches!(
            local_hostname("syn\u{e9}th"),
            Err(MdnsError::Hostname)
        ));
    }

    /// Spec: m2-124/4.6#1
    #[test]
    fn a_hosts_service_ttl_is_at_most_one_minute() {
        let info = service_info(&identity("Keys", "DEV-1"), "keys", &[], 5004).unwrap();
        assert!(info.get_host_ttl() <= 60);
        assert!(info.get_other_ttl() <= 60);
    }

    /// Spec: m2-124/4.4#1
    #[test]
    fn the_published_record_carries_the_txt_properties_of_the_identity() {
        let host = identity("MIDI Workbench", "173ACEHDI3nVAUiFH");
        let info = service_info(&host, "workbench", &[], 5004).unwrap();
        assert_eq!(info.get_type(), SERVICE_TYPE);
        assert_eq!(
            info.get_property_val_str(KEY_ENDPOINT_NAME),
            Some("MIDI Workbench")
        );
        assert_eq!(
            info.get_property_val_str(KEY_PRODUCT_INSTANCE_ID),
            Some("173ACEHDI3nVAUiFH")
        );
        assert_eq!(info.get_properties().iter().count(), 2);
    }
}
