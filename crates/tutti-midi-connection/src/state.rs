//! [`ConnectionState`].

use tutti_midi_os::Error;

/// Where a connection is, from [`InputConnection::state`](crate::InputConnection::state) and
/// [`OutputConnection::state`](crate::OutputConnection::state).
///
/// Not every change of state has an event of the connection's function. A port that is missing says
/// nothing: ask after [`Ports::ready`](crate::Ports::ready), when the
/// [list of ports changes](crate::Ports::add_change_notifier), and after `set_config`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ConnectionState {
    /// The list of ports is not there yet, the config that was set last is not applied, or a port
    /// is being opened.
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
