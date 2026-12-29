//! [`PublishedPorts`]: the ports that the program publishes, as connections see and open them.
//!
//! A system lists a program none of its own ports, so they are kept here and put beside the
//! system's. An input connection opens one as its [`Receiver`], an output connection as its
//! [`Sender`], and from there on it is a port like any other. Removing one is what is particular:
//! its notes are ended before it leaves the list, or they would wait for it to come back, as for a
//! device that is unplugged.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use tutti_midi_os::virtual_endpoint::{Receiver, Sender};
use tutti_midi_os::{Port, PortId};
use tutti_rt_lock::Mutex;
use web_time::Instant;

use crate::page_local::PageLocal;

#[derive(Default)]
pub(crate) struct PublishedPorts(Mutex<Vec<PublishedPort>>);

pub(super) struct PublishedPort {
    port: Port,
    receiver: PageLocal<Receiver>,
    sender: PageLocal<Sender>,
    /// Set once the app removes the port: nothing new is sent to it. The open outputs share it.
    is_closing: Arc<AtomicBool>,
    removal: Option<PortRemoval>,
}

/// A removal that the app has asked for.
struct PortRemoval {
    /// When the ends of notes that the port still refuses are given up.
    give_up_at: Instant,
    /// Dropped with the port's entry, which ends the wait of the close.
    _on_removed: mpsc::Sender<()>,
}

impl PublishedPort {
    /// Whether neither the system nor a failure has closed it.
    fn is_up(&self) -> bool {
        let is_receiving = self.receiver.with(|receiver| !receiver.is_closed());
        let is_sending = self.sender.with(|sender| !sender.is_closed());
        is_receiving == Some(true) && is_sending == Some(true)
    }
}

impl PublishedPorts {
    pub(crate) fn add(&self, port: Port, receiver: Receiver, sender: Sender) {
        self.0.lock().push(PublishedPort {
            port,
            receiver: PageLocal::new(receiver),
            sender: PageLocal::new(sender),
            is_closing: Arc::default(),
            removal: None,
        });
    }

    /// Returns those that connections can have open.
    pub(super) fn list(&self) -> Vec<Port> {
        let ports = self.0.lock();
        let up = ports.iter().filter(|published| published.is_up());
        up.map(|published| published.port.clone()).collect()
    }

    /// Returns what reads `port`, if it is one of these.
    pub(super) fn find_receiver(&self, port: &Port) -> Option<Receiver> {
        let ports = self.0.lock();
        let published = ports
            .iter()
            .find(|published| published.port.id == port.id)?;
        published.receiver.with(Clone::clone)
    }

    /// Returns what sends to those that read `port`, if it is one of these, with what says that
    /// the port is being removed.
    pub(super) fn find_sender(&self, port: &Port) -> Option<(Sender, Arc<AtomicBool>)> {
        let ports = self.0.lock();
        let published = ports
            .iter()
            .find(|published| published.port.id == port.id)?;
        let sender = published.sender.with(Clone::clone)?;
        Some((sender, Arc::clone(&published.is_closing)))
    }

    /// Throws away what has arrived at the ports that no input has open.
    pub(super) fn discard_unread_arrivals(&self, is_open: impl Fn(&Port) -> bool) {
        for published in self.0.lock().iter() {
            if !is_open(&published.port) {
                published
                    .receiver
                    .with(|receiver| while receiver.next_event().is_some() {});
            }
        }
    }

    /// Takes that the app removes the port `id`. `on_removed` is dropped once it is removed.
    pub(super) fn begin_removal(
        &self,
        id: PortId,
        give_up_at: Instant,
        on_removed: mpsc::Sender<()>,
    ) {
        let mut ports = self.0.lock();
        if let Some(published) = ports.iter_mut().find(|published| published.port.id == id) {
            // The routes' locks, taken next to end the notes, order this before later sends.
            published.is_closing.store(true, Ordering::Relaxed);
            published.removal = Some(PortRemoval {
                give_up_at,
                _on_removed: on_removed,
            });
        }
    }

    /// Returns the ports whose removal goes on, each with when to give up its ends, and whether
    /// there is still a port to send them to.
    pub(super) fn removals(&self) -> Vec<(Port, Instant, bool)> {
        let ports = self.0.lock();
        let removals = ports.iter().filter_map(|published| {
            let removal = published.removal.as_ref()?;
            let port = published.port.clone();
            Some((port, removal.give_up_at, published.is_up()))
        });
        removals.collect()
    }

    /// Takes the port `id` out. The wait of its close ends when what is returned is dropped.
    pub(super) fn remove(&self, id: PortId) -> Option<PublishedPort> {
        let mut ports = self.0.lock();
        let index = ports.iter().position(|published| published.port.id == id)?;
        Some(ports.remove(index))
    }
}
