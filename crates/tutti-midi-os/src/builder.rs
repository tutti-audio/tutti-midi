//! [`Builder`]: the settings of a [`Client`], checked when it opens.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tutti_rt_lock::Mutex;

use crate::custom::{ClientInterface, Context, Settings, WasmNotSendSync};
use crate::notify::Notify;
use crate::{Backend, Client, Error};

/// The longest client name in bytes where the operating system limits it: alsa-lib keeps
/// [`tutti_alsa::MAX_CLIENT_NAME`] (`snd_seq_set_client_name`).
#[cfg(all(target_os = "linux", alsa_backend))]
const MAX_NAME_BYTES: Option<usize> = Some(tutti_alsa::MAX_CLIENT_NAME);
/// The longest client name in bytes where the operating system limits it: no other backend limits
/// it.
#[cfg(not(all(target_os = "linux", alsa_backend)))]
const MAX_NAME_BYTES: Option<usize> = None;

/// The name of a client opened with no [`name`](Builder::name), when the executable has none.
const FALLBACK_NAME: &str = "midi";

/// The settings of a [`Client`], and the call that opens it.
///
/// Use [`Client::open`] if the defaults will do. Use a `Builder` to name your program, to be told
/// when something arrives, or to change a limit.
///
/// # Platform-specific behavior
///
/// `Builder` is `Send` and `Sync`, except on `wasm32-unknown-unknown`, where the
/// [`notify`](Self::notify) function need not be either.
///
/// # Examples
///
/// Name the program as other applications will see it, then open:
///
/// ```no_run
/// use tutti_midi_os::Builder;
///
/// let client = Builder::new().name("my synth").open()?;
/// # Ok::<(), tutti_midi_os::Error>(())
/// ```
///
/// [`open`](Self::open) checks every setting, before it touches the system. A value out of range is
/// refused by name:
///
/// ```
/// use tutti_midi_os::{Builder, Error};
///
/// let refused = Builder::new().name("").open();
/// assert!(matches!(refused, Err(Error::InvalidInput { setting: "name", .. })));
/// ```
///
/// `Builder` is not `Clone`, because the function given to
/// [`custom`](Self::custom) runs once.
#[derive(Debug)]
#[must_use = "a Builder does nothing until `open`"]
pub struct Builder {
    name: Option<String>,
    event_capacity: usize,
    scheduled_capacity: usize,
    sysex_capacity: usize,
    list_interval: Duration,
    start_timeout: Duration,
    publish_timeout: Duration,
    close_timeout: Duration,
    sysex: bool,
    notify: Option<Notify>,
    pub(crate) backend: Option<Backend>,
    custom: Mutex<Option<CustomOpen>>,
}

/// The function [`Builder::custom`] was given, with the backend it makes behind a trait object.
pub(crate) type CustomOpenFn =
    dyn FnOnce(Context) -> Result<Arc<dyn ClientInterface>, Error> + Send;

/// The function [`Builder::custom`] was given.
struct CustomOpen(Box<CustomOpenFn>);

impl fmt::Debug for CustomOpen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CustomOpen(..)")
    }
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    /// The largest [`event_capacity`](Self::event_capacity): about a million events.
    ///
    /// A queue of [`Port`](crate::Port)s that size takes some hundreds of megabytes.
    pub const MAX_EVENT_CAPACITY: usize = 1_048_576;

    /// The largest [`scheduled_capacity`](Self::scheduled_capacity).
    pub const MAX_SCHEDULED_CAPACITY: usize = 1_048_576;

    /// The largest [`sysex_capacity`](Self::sysex_capacity): 64 MiB.
    pub const MAX_SYSEX_CAPACITY: usize = 67_108_864;

    /// Creates a builder with every setting at its default.
    pub fn new() -> Self {
        Self {
            name: None,
            event_capacity: 4096,
            scheduled_capacity: 1024,
            sysex_capacity: 65_536,
            list_interval: Duration::from_secs(1),
            start_timeout: Duration::from_secs(30),
            publish_timeout: Duration::from_secs(2),
            close_timeout: Duration::from_secs(5),
            sysex: true,
            notify: None,
            backend: None,
            custom: Mutex::new(None),
        }
    }

    /// Sets the client's name, which other applications see.
    ///
    /// The default is the executable's file name without its extension, or `"midi"` if it has none.
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux the name is set with `snd_seq_set_client_name` and may be at most 63 bytes. No
    /// other system limits its length here. On macOS the first client of the process names it, and
    /// a later client with another name uses that one.
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] if the name is empty or contains a NUL,
    /// or is longer than the system allows.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi_os::Builder;
    ///
    /// let client = Builder::new().name("My Sequencer").open()?;
    /// # Ok::<(), tutti_midi_os::Error>(())
    /// ```
    pub fn name(mut self, name: &str) -> Self {
        self.name = Some(name.to_owned());
        self
    }

    /// Sets how many unread events or arrivals each queue keeps.
    ///
    /// The [`Client`] has one queue for its events, and every [`Input`](crate::Input) and
    /// [`VirtualEndpoint`](crate::VirtualEndpoint) has one for arrivals. When a queue is full the
    /// next item is lost and counted. The default is 4096.
    ///
    /// Each queue is allocated at full size when it is created. At the default that is about 100
    /// KiB for an input and about 900 KiB for the client's events.
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] unless `events` is between 1 and
    /// [`MAX_EVENT_CAPACITY`](Self::MAX_EVENT_CAPACITY):
    ///
    /// ```
    /// use tutti_midi_os::{Builder, Error};
    ///
    /// let refused = Builder::new().event_capacity(0).open();
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "event_capacity", .. })));
    /// ```
    pub fn event_capacity(mut self, events: usize) -> Self {
        self.event_capacity = events;
        self
    }

    /// Sets how many packets one output keeps waiting for [`send_at`](crate::Output::send_at).
    ///
    /// A `send_at` that would pass the limit is refused. The default is 1024.
    ///
    /// # Platform-specific behavior
    ///
    /// WinMM, Core MIDI and Windows MIDI Services use this limit. On Linux the kernel's queue keeps
    /// scheduled packets and in a browser Web MIDI does, each within its own limits, so there it
    /// does nothing.
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] unless `packets` is between 1 and
    /// [`MAX_SCHEDULED_CAPACITY`](Self::MAX_SCHEDULED_CAPACITY).
    ///
    /// # Examples
    ///
    /// A value of zero is refused when the client opens, before the system is touched:
    ///
    /// ```
    /// use tutti_midi_os::{Builder, Error};
    ///
    /// let refused = Builder::new().scheduled_capacity(0).open();
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "scheduled_capacity", .. })));
    /// ```
    pub fn scheduled_capacity(mut self, packets: usize) -> Self {
        self.scheduled_capacity = packets;
        self
    }

    /// Sets the longest System Exclusive message that is put together from MIDI 1.0 bytes.
    ///
    /// *System Exclusive* is MIDI's message for a maker's own data, of any length. A longer message
    /// is dropped whole and counted. The default is 65 536 bytes.
    ///
    /// # Platform-specific behavior
    ///
    /// Only WinMM and Web MIDI, which deliver bytes, use this. The other systems deliver whole
    /// packets.
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] unless `bytes` is between 1 and
    /// [`MAX_SYSEX_CAPACITY`](Self::MAX_SYSEX_CAPACITY).
    ///
    /// # Examples
    ///
    /// A value of zero is refused when the client opens, before the system is touched:
    ///
    /// ```
    /// use tutti_midi_os::{Builder, Error};
    ///
    /// let refused = Builder::new().sysex_capacity(0).open();
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "sysex_capacity", .. })));
    /// ```
    pub fn sysex_capacity(mut self, bytes: usize) -> Self {
        self.sysex_capacity = bytes;
        self
    }

    /// Sets how often WinMM looks for new and removed ports.
    ///
    /// The default is one second.
    ///
    /// # Platform-specific behavior
    ///
    /// WinMM gives no notice of a change, so the crate lists again. The other systems report
    /// changes themselves and ignore this.
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] if `interval` is zero.
    ///
    /// # Examples
    ///
    /// A value of zero is refused when the client opens, before the system is touched:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_midi_os::{Builder, Error};
    ///
    /// let refused = Builder::new().list_interval(Duration::ZERO).open();
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "list_interval", .. })));
    /// ```
    pub fn list_interval(mut self, interval: Duration) -> Self {
        self.list_interval = interval;
        self
    }

    /// Sets how long the system's MIDI service may take to start.
    ///
    /// Past it the client ends with [`Error::TimedOut`], which [`Client::error`] returns and the
    /// [`notify`](Self::notify) function reports. The default is 30 seconds.
    ///
    /// The call into the system cannot be cancelled. [`Client::close`] and dropping the client wait
    /// for it at most [`close_timeout`](Self::close_timeout), then leave it on its thread.
    ///
    /// # Platform-specific behavior
    ///
    /// - Windows MIDI Services: the time to start the service if it is stopped. Starting it took a
    ///   little over ten seconds on Windows 11 25H2 (Preview 15).
    /// - macOS: the time to retry making the client while the MIDI server starts.
    /// - Other systems ignore it. A browser may be waiting for the user's permission, which this
    ///   does not limit.
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] if `timeout` is zero.
    ///
    /// # Examples
    ///
    /// A value of zero is refused when the client opens, before the system is touched:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_midi_os::{Builder, Error};
    ///
    /// let refused = Builder::new().start_timeout(Duration::ZERO).open();
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "start_timeout", .. })));
    /// ```
    pub fn start_timeout(mut self, timeout: Duration) -> Self {
        self.start_timeout = timeout;
        self
    }

    /// Sets how long [`Client::publish`] waits for the client to start on Core MIDI, and how long it
    /// retries each step.
    ///
    /// The default is 2 seconds.
    ///
    /// # Platform-specific behavior
    ///
    /// The client starts on another thread after [`open`](Self::open) returned, and Core MIDI may
    /// refuse a step for a while (`kMIDINotPermitted`). The call blocks through both. Other systems
    /// ignore this.
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] if `timeout` is zero.
    ///
    /// # Examples
    ///
    /// A value of zero is refused when the client opens, before the system is touched:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_midi_os::{Builder, Error};
    ///
    /// let refused = Builder::new().publish_timeout(Duration::ZERO).open();
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "publish_timeout", .. })));
    /// ```
    pub fn publish_timeout(mut self, timeout: Duration) -> Self {
        self.publish_timeout = timeout;
        self
    }

    /// Sets the longest a `close` waits.
    ///
    /// It limits [`Output::close`](crate::Output::close), which waits for scheduled packets to be
    /// sent, and [`Input::close`](crate::Input::close) and
    /// [`VirtualEndpoint::close`](crate::VirtualEndpoint::close), which wait for the system. A wait
    /// that reaches it ends with [`Error::TimedOut`]. The default is 5 seconds.
    ///
    /// # Platform-specific behavior
    ///
    /// On WinMM the limit applies to each step: three for an input, and two for an output (the
    /// scheduled packets, then the release).
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] if `timeout` is zero.
    ///
    /// # Examples
    ///
    /// A value of zero is refused when the client opens, before the system is touched:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_midi_os::{Builder, Error};
    ///
    /// let refused = Builder::new().close_timeout(Duration::ZERO).open();
    /// assert!(matches!(refused, Err(Error::InvalidInput { setting: "close_timeout", .. })));
    /// ```
    pub fn close_timeout(mut self, timeout: Duration) -> Self {
        self.close_timeout = timeout;
        self
    }

    /// Sets whether Web MIDI may send and receive System Exclusive messages.
    ///
    /// The default is `true`. With it, the browser may ask the user for permission when the client
    /// opens, and [`start_timeout`](Self::start_timeout) does not limit how long the user takes.
    /// Without it, the browser refuses such a message and the output counts it lost.
    ///
    /// # Platform-specific behavior
    ///
    /// Only a web browser uses this (`MIDIOptions.sysex`). Other systems ignore it.
    ///
    /// # Examples
    ///
    /// A web page that needs no System Exclusive, so the browser has less to ask the user:
    ///
    /// ```no_run
    /// use tutti_midi_os::Builder;
    ///
    /// let client = Builder::new().sysex(false).open()?;
    /// # Ok::<(), tutti_midi_os::Error>(())
    /// ```
    pub fn sysex(mut self, enabled: bool) -> Self {
        self.sysex = enabled;
        self
    }

    /// Sets a function to call when something may be ready to read.
    ///
    /// Use it to wake the thread that calls `next_event`, so that it does not have to poll. It is
    /// called after an event or an arrival is queued, and when the client or one of its handles
    /// ends with an error. It may also be called when there is nothing to read.
    ///
    /// The function may run on any thread and must not block: signal a channel, or wake a task. It
    /// may call the client. It runs at most once for each batch of deliveries. It is not called for
    /// packets you send, but it is when a send fails for good (a
    /// [`send_at`](crate::Output::send_at) the system refuses).
    ///
    /// If it panics, the panic is caught and the client, or the input it was called for, ends with
    /// [`Error::Panicked`] (the [`custom`](crate::custom) module has the table). After the client
    /// closes or ends with an error, the function is dropped and never called again.
    ///
    /// # Platform-specific behavior
    ///
    /// On `wasm32-unknown-unknown` the function need only be `'static`, so it may keep the page's
    /// own objects.
    ///
    /// # Examples
    ///
    /// A channel with room for one signal wakes a waiting thread:
    ///
    /// ```no_run
    /// use std::sync::mpsc;
    /// use tutti_midi_os::Builder;
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let (wake, woken) = mpsc::sync_channel(1);
    /// let client = Builder::new()
    ///     // A signal that is already waiting is enough, so a full channel is fine.
    ///     .notify(move || {
    ///         let _ = wake.try_send(());
    ///     })
    ///     .open()?;
    ///
    /// woken.recv()?; // Sleeps until the client has something.
    /// while let Some(event) = client.next_event() {
    ///     println!("{event:?}");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn notify(mut self, notify: impl Fn() + WasmNotSendSync + 'static) -> Self {
        self.notify = Some(Notify::new(notify));
        self
    }

    /// Sets a backend of your own for the client to use.
    ///
    /// `open` is called once, by [`Builder::open`], on the calling thread, after the settings are
    /// checked. It receives a [`Context`] and returns the backend. See the
    /// [`custom`](crate::custom) module, which has a complete example.
    ///
    /// # Errors
    ///
    /// [`open`](Self::open) returns what `open` returns, and [`Error::InvalidInput`] if
    /// [`backend`](Self::backend) was called too.
    pub fn custom<C: ClientInterface>(
        self,
        open: impl FnOnce(Context) -> Result<C, Error> + Send + 'static,
    ) -> Self {
        let open =
            move |context| open(context).map(|client| Arc::new(client) as Arc<dyn ClientInterface>);
        *self.custom.lock() = Some(CustomOpen(Box::new(open)));
        self
    }

    /// Checks the settings and opens the [`Client`].
    ///
    /// It returns at once. A step that can wait, such as starting the system's MIDI service,
    /// finishes on the crate's thread. Then the client queues
    /// [`Event::Ready`](crate::Event::Ready). If the step fails, or takes longer than
    /// [`start_timeout`](Self::start_timeout), the client ends with an error that [`Client::error`]
    /// returns.
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux with an alsa-lib older than 1.2.13, on a target with no backend, and on Windows
    /// with the chosen backend's cargo feature off, this returns [`Error::Unsupported`]. On macOS a
    /// second client in one process is [`Error::ResourceBusy`].
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidInput`] if a setting is out of range, or both [`backend`](Self::backend)
    ///   and [`custom`](Self::custom) were called.
    /// - [`Error::Unsupported`] if there is no backend to open.
    /// - [`Error::Unavailable`], [`Error::PermissionDenied`] or [`Error::Os`] if the system refuses
    ///   the first call.
    /// - [`Error::ResourceBusy`] if the system allows no further client.
    /// - [`Error::Thread`] if the system refuses a thread.
    /// - Whatever the function given to [`custom`](Self::custom) returns.
    ///
    /// # Examples
    ///
    /// See the [type's examples](Self#examples).
    pub fn open(self) -> Result<Client, Error> {
        let custom = self.custom.lock().take();
        if custom.is_some() && self.backend.is_some() {
            return Err(Error::invalid(
                "backend",
                "not with `custom`: a client has one backend",
            ));
        }
        let settings = self.settings()?;
        Client::start(
            settings,
            self.notify,
            self.backend,
            custom.map(|open| open.0),
        )
    }

    /// The checked settings.
    pub(crate) fn settings(&self) -> Result<Settings, Error> {
        let name = match &self.name {
            Some(name) => check_name(name.clone())?,
            None => default_name(),
        };
        for (setting, value, most) in [
            (
                "event_capacity",
                self.event_capacity,
                Self::MAX_EVENT_CAPACITY,
            ),
            (
                "scheduled_capacity",
                self.scheduled_capacity,
                Self::MAX_SCHEDULED_CAPACITY,
            ),
            (
                "sysex_capacity",
                self.sysex_capacity,
                Self::MAX_SYSEX_CAPACITY,
            ),
        ] {
            if value == 0 {
                return Err(Error::invalid(setting, "at least 1"));
            }
            if value > most {
                return Err(Error::invalid(setting, format!("at most {most}")));
            }
        }
        for (setting, value) in [
            ("list_interval", self.list_interval),
            ("start_timeout", self.start_timeout),
            ("publish_timeout", self.publish_timeout),
            ("close_timeout", self.close_timeout),
        ] {
            if value.is_zero() {
                return Err(Error::invalid(setting, "non-zero"));
            }
        }
        Ok(Settings {
            name,
            event_capacity: self.event_capacity,
            scheduled_capacity: self.scheduled_capacity,
            sysex_capacity: self.sysex_capacity,
            list_interval: self.list_interval,
            start_timeout: self.start_timeout,
            publish_timeout: self.publish_timeout,
            close_timeout: self.close_timeout,
            sysex: self.sysex,
        })
    }
}

/// `name` if it is a client name: not empty, no NUL, and within the operating system's limit.
fn check_name(name: String) -> Result<String, Error> {
    if name.is_empty() {
        return Err(Error::invalid("name", "at least one byte"));
    }
    if name.contains('\0') {
        return Err(Error::invalid("name", "no NUL"));
    }
    if let Some(max) = MAX_NAME_BYTES
        && name.len() > max
    {
        return Err(Error::invalid("name", format!("at most {max} bytes")));
    }
    Ok(name)
}

/// The executable's file name without its extension, cut to the operating system's limit at a
/// character boundary, else [`FALLBACK_NAME`].
fn default_name() -> String {
    let stem = std::env::current_exe().ok().and_then(|path| {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::to_owned)
    });
    let Some(mut stem) = stem.filter(|stem| !stem.is_empty() && !stem.contains('\0')) else {
        return FALLBACK_NAME.to_owned();
    };
    if let Some(max) = MAX_NAME_BYTES {
        stem.truncate(stem.floor_char_boundary(max));
    }
    stem
}

#[cfg(test)]
mod tests;
