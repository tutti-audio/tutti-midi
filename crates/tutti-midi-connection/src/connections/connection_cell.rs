//! [`ConnectionCell`]: what a connection and the thread of `Ports` tell each other.

use tutti_midi_os::tutti_units::Losses;
use tutti_midi_os::{Error, Port};
use tutti_rt_lock::Mutex;

use crate::ConnectionState;

/// A config that a connection is set to.
pub(crate) trait PortChoice: Clone + PartialEq {
    /// Whether it may take a connection off a port that `applied` has it on: it asks for another
    /// port, or no longer for one of the same name.
    fn asks_for_another_port(&self, applied: &Self) -> bool;
}

/// The one thing that a connection reads, so that every read works in a function of a connection:
/// nothing else is locked or called under its lock.
///
/// The app writes the config that it sets. The thread of `Ports` writes the rest, from its tables,
/// before it calls a function of the app.
pub(crate) struct ConnectionCell<C>(Mutex<CellContents<C>>);

struct CellContents<C> {
    set: C,
    /// The config that `reading` is of. Until it is what was set, that is pending.
    applied: C,
    reading: Reading,
    /// How often the app has asked to open the ports again, and how often of those `reading` is of.
    /// Until both are equal, that is pending.
    reopen_calls: u64,
    applied_reopen_calls: u64,
    /// Whether the app has dropped the connection in a function of a connection, and the thread
    /// of `Ports` has yet to remove it.
    is_dropped: bool,
}

/// What a connection's reads answer.
pub(crate) struct Reading {
    pub(crate) state: ConnectionState,
    pub(crate) open_ports: Vec<Port>,
    pub(crate) ports_not_opened: Vec<(Port, Error)>,
    pub(crate) error: Option<Error>,
    /// What an input has lost. An output counts its losses where it sends.
    pub(crate) losses: Losses,
}

impl<C: PortChoice> ConnectionCell<C> {
    pub(crate) fn new(config: C) -> Self {
        Self(Mutex::new(CellContents {
            set: config.clone(),
            applied: config,
            reading: Reading {
                state: ConnectionState::Opening,
                open_ports: Vec::new(),
                ports_not_opened: Vec::new(),
                error: None,
                losses: Losses::ZERO,
            },
            is_dropped: false,
            reopen_calls: 0,
            applied_reopen_calls: 0,
        }))
    }

    /// Returns the config that was set last.
    pub(crate) fn config(&self) -> C {
        self.0.lock().set.clone()
    }

    /// Returns what `read` takes from the config that was set last.
    pub(super) fn read_config<R>(&self, read: impl FnOnce(&C) -> R) -> R {
        read(&self.0.lock().set)
    }

    pub(crate) fn set_config(&self, config: C) {
        self.0.lock().set = config;
    }

    /// Records that the app has asked for the ports to be opened again.
    pub(crate) fn ask_to_reopen(&self) {
        self.0.lock().reopen_calls += 1;
    }

    /// Returns how often the app has asked for that, if it is more often than `applied_calls`.
    pub(super) fn pending_reopen(&self, applied_calls: u64) -> Option<u64> {
        let calls = self.0.lock().reopen_calls;
        (calls != applied_calls).then_some(calls)
    }

    /// Whether the app has asked for the ports to be opened again, and the reads do not show it
    /// yet.
    pub(super) fn is_asking_to_reopen(&self) -> bool {
        let contents = self.0.lock();
        contents.reopen_calls != contents.applied_reopen_calls
    }

    /// Records that the app has dropped the connection, so that its function is called no more.
    pub(super) fn mark_dropped(&self) {
        self.0.lock().is_dropped = true;
    }

    pub(super) fn is_dropped(&self) -> bool {
        self.0.lock().is_dropped
    }

    /// Returns the config that was set, if it is not `applied`.
    pub(super) fn pending(&self, applied: &C) -> Option<C> {
        let contents = self.0.lock();
        (contents.set != *applied).then(|| contents.set.clone())
    }

    /// Whether the config that was set asks for another port than the one that the reads are of.
    pub(super) fn is_asking_for_another_port(&self) -> bool {
        let contents = self.0.lock();
        contents.set.asks_for_another_port(&contents.applied)
    }

    pub(super) fn write(&self, applied: C, applied_reopen_calls: u64, reading: Reading) {
        let mut contents = self.0.lock();
        contents.applied = applied;
        contents.applied_reopen_calls = applied_reopen_calls;
        // What was there is dropped after the lock.
        let old = std::mem::replace(&mut contents.reading, reading);
        drop(contents);
        drop(old);
    }

    /// Ends a connection that was never made.
    pub(crate) fn mark_ended(&self, error: Error) {
        let mut contents = self.0.lock();
        contents.reading.state = ConnectionState::Ended(error.clone());
        contents.reading.error = Some(error);
    }

    pub(crate) fn state(&self) -> ConnectionState {
        let contents = self.0.lock();
        let state = &contents.reading.state;
        let is_pending = contents.set.asks_for_another_port(&contents.applied);
        // Where nothing is open and no port did not work, there is nothing to open again.
        let has_port_to_reopen = match state {
            ConnectionState::Running => !contents.reading.open_ports.is_empty(),
            ConnectionState::Lost(error) => error.is_some(),
            ConnectionState::Opening | ConnectionState::Ended(_) => false,
        };
        let is_reopening =
            contents.reopen_calls != contents.applied_reopen_calls && has_port_to_reopen;
        if is_reopening || is_pending && !matches!(state, ConnectionState::Ended(_)) {
            return ConnectionState::Opening;
        }
        state.clone()
    }

    pub(crate) fn open_ports(&self) -> Vec<Port> {
        self.0.lock().reading.open_ports.clone()
    }

    pub(crate) fn ports_not_opened(&self) -> Vec<(Port, Error)> {
        self.0.lock().reading.ports_not_opened.clone()
    }

    pub(crate) fn error(&self) -> Option<Error> {
        self.0.lock().reading.error.clone()
    }

    pub(crate) fn losses(&self) -> Losses {
        self.0.lock().reading.losses
    }
}
