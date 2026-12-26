//! [`Capabilities`]: what a client's backend can do.

/// What a client's backend can do, such as create a virtual device or carry MIDI 2.0.
///
/// Ask [`Client::capabilities`](crate::Client::capabilities) before offering a feature. Each
/// method says what the backend supports, not what works at this moment: a backend that can
/// publish reports it even while the system refuses.
///
/// A [`custom`](crate::custom) backend reports its own through
/// [`ClientInterface::capabilities`](crate::custom::ClientInterface::capabilities).
///
/// # Platform-specific behavior
///
/// Each method of this type says which systems report it.
///
/// # Examples
///
/// A backend that reports nothing has none of them:
///
/// ```
/// use tutti_midi_os::Capabilities;
///
/// let none = Capabilities::default();
/// assert!(!none.has_virtual_endpoint() && !none.has_midi2());
/// assert!(!none.has_endpoint_info() && !none.has_sysex());
/// ```
///
/// `Capabilities` is `Send` and `Sync`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Capabilities {
    virtual_endpoint: bool,
    midi2: bool,
    endpoint_info: bool,
    sysex: bool,
    byte_stream: bool,
}

impl Capabilities {
    /// Creates the capabilities of a backend that has none.
    ///
    /// # Examples
    ///
    /// A backend adds what it can do:
    ///
    /// ```
    /// use tutti_midi_os::Capabilities;
    ///
    /// let capabilities = Capabilities::new().with_virtual_endpoint(true).with_sysex(true);
    /// assert!(capabilities.has_virtual_endpoint() && capabilities.has_sysex());
    /// assert!(!capabilities.has_midi2());
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self {
            virtual_endpoint: false,
            midi2: false,
            endpoint_info: false,
            sysex: false,
            byte_stream: false,
        }
    }

    /// Returns `true` if [`Client::publish`](crate::Client::publish) can create a virtual device.
    ///
    /// # Platform-specific behavior
    ///
    /// Linux and macOS report `true`; Windows and web browsers `false`.
    #[must_use]
    pub const fn has_virtual_endpoint(&self) -> bool {
        self.virtual_endpoint
    }

    /// Returns `true` if a port can speak MIDI 2.0.
    ///
    /// # Platform-specific behavior
    ///
    /// Linux, macOS and Windows MIDI Services report `true`; WinMM and web browsers `false`.
    #[must_use]
    pub const fn has_midi2(&self) -> bool {
        self.midi2
    }

    /// Returns `true` if a port can report details of its device
    /// ([`Port::endpoint`](crate::Port::endpoint)).
    ///
    /// # Platform-specific behavior
    ///
    /// Linux, macOS and Windows MIDI Services report `true`; WinMM and web browsers `false`.
    #[must_use]
    pub const fn has_endpoint_info(&self) -> bool {
        self.endpoint_info
    }

    /// Returns `true` if System Exclusive messages (a maker's own data) can be sent and received.
    ///
    /// # Platform-specific behavior
    ///
    /// Every system reports `true`, except a web browser opened without
    /// [`Builder::sysex`](crate::Builder::sysex).
    #[must_use]
    pub const fn has_sysex(&self) -> bool {
        self.sysex
    }

    /// Returns `true` if the backend carries MIDI 1.0 bytes, as WinMM and Web MIDI do.
    ///
    /// Then a packet with no byte form is refused on send with
    /// [`Error::NoByteStreamForm`](crate::Error::NoByteStreamForm) and counted lost on arrival. Bytes
    /// have no Group, so the Group of a packet you send is not used (M2-104 section 6.2).
    ///
    /// # Platform-specific behavior
    ///
    /// WinMM and web browsers report `true`; the others `false`.
    #[must_use]
    pub const fn is_byte_stream(&self) -> bool {
        self.byte_stream
    }

    /// Sets [`has_virtual_endpoint`](Self::has_virtual_endpoint).
    ///
    /// # Examples
    ///
    /// See the example of [`new`](Self::new).
    #[must_use]
    pub const fn with_virtual_endpoint(mut self, yes: bool) -> Self {
        self.virtual_endpoint = yes;
        self
    }

    /// Sets [`has_midi2`](Self::has_midi2).
    ///
    /// # Examples
    ///
    /// See the example of [`new`](Self::new).
    #[must_use]
    pub const fn with_midi2(mut self, yes: bool) -> Self {
        self.midi2 = yes;
        self
    }

    /// Sets [`has_endpoint_info`](Self::has_endpoint_info).
    ///
    /// # Examples
    ///
    /// See the example of [`new`](Self::new).
    #[must_use]
    pub const fn with_endpoint_info(mut self, yes: bool) -> Self {
        self.endpoint_info = yes;
        self
    }

    /// Sets [`is_byte_stream`](Self::is_byte_stream).
    ///
    /// # Examples
    ///
    /// See the example of [`new`](Self::new).
    #[must_use]
    pub const fn with_byte_stream(mut self, yes: bool) -> Self {
        self.byte_stream = yes;
        self
    }

    /// Sets [`has_sysex`](Self::has_sysex).
    ///
    /// # Examples
    ///
    /// See the example of [`new`](Self::new).
    #[must_use]
    pub const fn with_sysex(mut self, yes: bool) -> Self {
        self.sysex = yes;
        self
    }
}
