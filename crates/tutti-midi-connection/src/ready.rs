//! [`PortsReady`]: the answer to whether the ports are listed.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::time::Duration;

use tutti_midi_os::Error;

use crate::connections::ThreadProgress;

/// Waits until the system has listed its ports. From [`Ports::ready`](crate::Ports::ready).
///
/// Await it, or wait with [`wait`](Self::wait) or [`wait_timeout`](Self::wait_timeout) where there
/// is no async runtime; a web page only awaits it. It needs no executor in particular and has no
/// timeout of its own: to give up, race it with a timer and drop it.
///
/// It ends with `Ok` once the ports are listed, with the error of the system if it has failed, and
/// with [`Error::Closed`] if the last [`Ports`](crate::Ports) and connection are dropped first: it
/// does not keep the ports open. Once it has ended with `Ok`, asking it again gives `Ok` until the
/// system fails.
///
/// # Examples
///
/// A function for any async runtime:
///
/// ```no_run
/// use tutti_midi_connection::Ports;
/// use tutti_midi_connection::tutti_midi_os::Error;
///
/// async fn print_ports(ports: &Ports) -> Result<(), Error> {
///     ports.ready().await?;
///     for port in ports.list() {
///         println!("{}", port.name);
///     }
///     Ok(())
/// }
/// ```
#[must_use = "it does nothing unless it is awaited or waited for"]
pub struct PortsReady {
    progress: Arc<ThreadProgress>,
    /// Where its waker is kept, once it has been polled and has to wait.
    waker_key: Option<u64>,
}

impl PortsReady {
    pub(crate) fn new(progress: Arc<ThreadProgress>) -> Self {
        Self {
            progress,
            waker_key: None,
        }
    }

    /// Blocks the thread until the ports are listed.
    ///
    /// It can wait for as long as the system takes, so most programs want
    /// [`wait_timeout`](Self::wait_timeout). Do not call it on the audio thread. In the function of
    /// a connection's event it returns at once, as the ports are listed by then.
    ///
    /// # Errors
    ///
    /// The error of the system if it has failed, and [`Error::Closed`] if the ports are closed
    /// first.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_connection::Ports;
    ///
    /// let ports = Ports::open()?;
    /// ports.ready().wait()?;
    /// # Ok::<(), tutti_midi_connection::tutti_midi_os::Error>(())
    /// ```
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub fn wait(&self) -> Result<(), Error> {
        self.progress.wait_until_ready(None)
    }

    /// Blocks the thread until the ports are listed, for at most `timeout`.
    ///
    /// After a timeout it can be asked again. As with [`wait`](Self::wait), do not call it on the
    /// audio thread, or in a function that was given to a connection.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`] after `timeout`, and as [`wait`](Self::wait).
    ///
    /// # Examples
    ///
    /// See [`Ports`](crate::Ports).
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub fn wait_timeout(&self, timeout: Duration) -> Result<(), Error> {
        self.progress.wait_until_ready(Some(timeout))
    }
}

impl Future for PortsReady {
    type Output = Result<(), Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        this.progress.poll_ready(&mut this.waker_key, cx.waker())
    }
}

impl Drop for PortsReady {
    fn drop(&mut self) {
        if let Some(key) = self.waker_key {
            self.progress.remove_waker(key);
        }
    }
}

impl fmt::Debug for PortsReady {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PortsReady").finish_non_exhaustive()
    }
}
