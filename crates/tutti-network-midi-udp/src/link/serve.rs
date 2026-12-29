//! The link's thread: starting it, and what it does until the link is closed.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use thread_priority::{ThreadPriority, set_current_thread_priority};
use tutti_rt_panic::catch;

use super::NetworkLink;
use super::state::Shared;
use crate::{Error, Role};

/// The name of the thread a link starts.
const THREAD_NAME: &str = "tutti-network-midi-udp";

impl<E: Role> NetworkLink<E> {
    /// Starts the link's thread: it raises its own priority (best effort), then runs [`serve`]
    /// under [`catch`], so a panic ends the thread as [`Error::Panicked`] and no further.
    pub(super) fn start(self) -> Result<Self, Error> {
        let shared = Arc::clone(&self.shared);
        let handle = std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                shared.lock().thread = Some(std::thread::current().id());
                // The socket thread is the input path: a refusal (no permission to raise) leaves
                // it at normal priority.
                let _ = set_current_thread_priority(ThreadPriority::Max);
                let ended = match catch(|| serve(&shared)) {
                    Ok(Ok(())) => None,
                    Ok(Err(error)) => Some(Error::socket(error)),
                    Err(_) => Some(Error::Panicked),
                };
                let failed = ended.is_some();
                {
                    let mut locked = shared.lock();
                    locked.discard_scheduled();
                    if let Some(error) = ended {
                        locked.failed = Some(error);
                        locked.closed = true;
                    }
                }
                if failed {
                    // Best effort, so that a peer need not wait for its own timeout: the socket
                    // may be what failed, and nobody repeats the Bye.
                    let _ = catch(|| {
                        shared.exchange(
                            |locked| locked.endpoint.power_down(shared.clock.now()),
                            |t| shared.send_datagram(t),
                        )
                    });
                    // The hook is the application's: a panic in it ends nothing more.
                    let _ = catch(|| shared.notify());
                }
            })
            .map_err(Error::thread)?;
        *self.thread.lock() = Some(handle);
        Ok(self)
    }
}

impl<E: Role> Shared<E> {
    /// Ends a blocking read of the thread by sending a zero-length UDP packet from the socket to
    /// itself: where the socket is bound to an unspecified address it is sent to loopback, which
    /// the socket receives on. The thread recognises it by its length and source port and does
    /// not pass it to the endpoint. A UDP packet that cannot be sent is not an error: the thread
    /// reads the clock again within its most wait anyway.
    pub(super) fn wake_thread(&self) {
        if let Ok(mut local) = self.socket.local_addr() {
            match local.ip() {
                IpAddr::V4(ip) if ip.is_unspecified() => {
                    local.set_ip(IpAddr::V4(Ipv4Addr::LOCALHOST));
                }
                IpAddr::V6(ip) if ip.is_unspecified() => {
                    local.set_ip(IpAddr::V6(Ipv6Addr::LOCALHOST));
                }
                _ => {}
            }
            let _ = self.socket.send_to(&[], local);
        }
    }
}

/// The thread's body: feeds the endpoint what the socket receives and keeps its timers and the
/// scheduled sends running, until the link is closed and has no Session.
///
/// The thread waits for incoming UDP packets for as long as the next deadline allows, but never
/// longer than the builder's [`max_wait`](crate::Builder::max_wait) and never shorter than its
/// [`min_wait`](crate::Builder::min_wait). It stops through a wake-up datagram (see
/// [`Shared::wake_thread`]) rather than a polled flag, with the most wait as the backstop if
/// that datagram is lost.
///
/// # Errors
///
/// An error of the socket: its address, its read timeout, a read, or a send of what the endpoint
/// queued.
pub(super) fn serve<E: Role>(shared: &Shared<E>) -> io::Result<()> {
    let Shared {
        socket,
        clock,
        waits,
        ..
    } = shared;
    let local = socket.local_addr()?;
    // Room for any UDP packet: Windows fails the read of one that the buffer cannot hold, which
    // would let any sender end the link.
    let mut buffer = vec![0; usize::from(u16::MAX)];
    loop {
        let wait = {
            let locked = shared.lock();
            if locked.closed && (locked.abandoned || locked.endpoint.is_idle()) {
                return Ok(());
            }
            locked
                .deadline()
                .map_or(waits.max, |at| at.saturating_duration_since(clock.now()))
                .min(waits.max)
                .max(waits.min)
        };
        socket.set_read_timeout(Some(wait))?;
        let received = read_result(socket.recv_from(&mut buffer))?;
        let ((arrived, fired), sent) = shared.exchange(
            |locked| {
                // One reading of the clock serves the whole turn.
                let now = clock.now();
                let mut arrived = false;
                if let Some((len, from)) = received
                    && !(len == 0 && from.port() == local.port())
                {
                    // The endpoint refuses one that is too long, and counts it.
                    locked.endpoint.on_udp_packet(from, &buffer[..len], now);
                    arrived = true;
                }
                (arrived, locked.handle_due(now))
            },
            |t| shared.send_datagram(t),
        );
        // After the locks are given up, so the hook may call the link.
        if arrived || fired {
            shared.notify();
        }
        sent?;
    }
}

/// The result of one read of the socket, for the thread: the UDP packet, or `None` where there is
/// none to handle. A read that timed out (`WouldBlock` or `TimedOut`, whichever the OS gives for
/// the read timeout), one a signal cut short (`Interrupted`) and one that reports an earlier send
/// reached a port with nobody behind it (`ConnectionReset`) end the wait with no UDP packet; the
/// thread turns again.
///
/// # Errors
///
/// Any other error of the socket.
pub(super) fn read_result(
    read: io::Result<(usize, SocketAddr)>,
) -> io::Result<Option<(usize, SocketAddr)>> {
    match read {
        Ok(received) => Ok(Some(received)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::Interrupted
                    | io::ErrorKind::ConnectionReset
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}
