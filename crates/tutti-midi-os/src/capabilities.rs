//! [`Capabilities`]: what a client's backend can do.

/// What a client's backend can do, as [`Client::capabilities`](crate::Client::capabilities)
/// reports it.
///
/// A [`custom`](crate::custom) backend reports its own through
/// [`ClientInterface::capabilities`](crate::custom::ClientInterface::capabilities); the default is
/// none of them. Each field is a plain fact about the backend, not about the machine: a backend
/// that can publish a virtual Endpoint reports it even where the system refuses one at the moment.
///
/// `Capabilities` is `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use tutti_midi_os::Capabilities;
///
/// // A backend that reports nothing has none of them.
/// let none = Capabilities::default();
/// assert!(!none.virtual_endpoint() && !none.midi2() && !none.endpoint_info() && !none.sysex());
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Capabilities {
    virtual_endpoint: bool,
    midi2: bool,
    endpoint_info: bool,
    sysex: bool,
}

impl Capabilities {
    /// The capabilities of the backend that reports none.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_midi_os::Capabilities;
    ///
    /// let capabilities = Capabilities::new().with_virtual_endpoint(true).with_sysex(true);
    /// assert!(capabilities.virtual_endpoint() && capabilities.sysex() && !capabilities.midi2());
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self {
            virtual_endpoint: false,
            midi2: false,
            endpoint_info: false,
            sysex: false,
        }
    }

    /// Whether [`Client::publish`](crate::Client::publish) can make a virtual UMP Endpoint.
    #[must_use]
    pub const fn virtual_endpoint(&self) -> bool {
        self.virtual_endpoint
    }

    /// Whether a port can be in MIDI 2.0 ([`Port::protocol`](crate::Port::protocol) is `Midi2`),
    /// so packets of MIDI 2.0 Channel Voice messages can be sent and arrive.
    #[must_use]
    pub const fn midi2(&self) -> bool {
        self.midi2
    }

    /// Whether a listed port can carry what the system reports of its UMP Endpoint
    /// ([`Port::endpoint`](crate::Port::endpoint)).
    #[must_use]
    pub const fn endpoint_info(&self) -> bool {
        self.endpoint_info
    }

    /// Whether System Exclusive messages can be sent and arrive.
    #[must_use]
    pub const fn sysex(&self) -> bool {
        self.sysex
    }

    /// Sets [`virtual_endpoint`](Self::virtual_endpoint).
    #[must_use]
    pub const fn with_virtual_endpoint(mut self, yes: bool) -> Self {
        self.virtual_endpoint = yes;
        self
    }

    /// Sets [`midi2`](Self::midi2).
    #[must_use]
    pub const fn with_midi2(mut self, yes: bool) -> Self {
        self.midi2 = yes;
        self
    }

    /// Sets [`endpoint_info`](Self::endpoint_info).
    #[must_use]
    pub const fn with_endpoint_info(mut self, yes: bool) -> Self {
        self.endpoint_info = yes;
        self
    }

    /// Sets [`sysex`](Self::sysex).
    #[must_use]
    pub const fn with_sysex(mut self, yes: bool) -> Self {
        self.sysex = yes;
        self
    }
}
