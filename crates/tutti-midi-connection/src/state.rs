//! [`ConnectionState`].

use tutti_midi_os::Error;

/// Where a connection is, from [`InputConnection::state`](crate::InputConnection::state) and
/// [`OutputConnection::state`](crate::OutputConnection::state).
///
/// It says where the thread of `Ports` is: a new connection is `Opening` until the thread has
/// looked at it, and a failure shows once the thread has seen it.
///
/// For a connection that names a port, every change that leads to `Running`, `Lost` or `Ended`
/// comes with an event of its function: `Opened`, `NotOpened`, `Closed`, `Missing` or `Ended`.
/// There is none for a function that panicked, which is called no more, and a config that is set
/// and then set back before it is applied changes nothing and says nothing.
///
/// An input that asks for all ports can change state without an event: when a port that did not
/// work goes away, which the [change notifier of the list](crate::Ports::add_change_notifier)
/// tells, and when `set_config` leaves it with no port to open.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ConnectionState {
    /// The list of ports is not there yet, a port is being opened, the config that was set last
    /// asks for another port and is not applied yet, or the app has called `reopen`. A change of the `latency_offset` alone
    /// does not make a connection `Opening`.
    Opening,
    /// The ports that the config asks for are open. An input that asks for all of them is also
    /// running while there are none, and while one of them is open, whichever others could not be.
    Running,
    /// Nothing is open. The port that the config names is missing, with `None`, or did not work,
    /// with why. It is opened when it is back, or tried again.
    ///
    /// An input that asks for all ports is in this state only if none of those there works.
    Lost(Option<Error>),
    /// The connection is over, for this reason: the MIDI system failed, or the connection's
    /// function panicked. Make a new one.
    Ended(Error),
}
