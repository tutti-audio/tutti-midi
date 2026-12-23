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
/// The longest client name in bytes where the operating system limits it: no other backend limits it.
#[cfg(not(all(target_os = "linux", alsa_backend)))]
const MAX_NAME_BYTES: Option<usize> = None;

/// The name of a client opened with no [`name`](Builder::name), when the executable has none.
const FALLBACK_NAME: &str = "midi";

/// Sets how a [`Client`] is opened, and opens it.
///
/// A `Builder` takes plain `std` types (a `&str`, a `Duration`, integers) and [`open`](Self::open)
/// checks them all: a setting out of range is [`Error::InvalidInput`], which names the setting and
/// its range. [`Client::open`] is the shortcut for `Builder::new().open()`. Each setting has a
/// default, chosen by this crate where the operating system has no value of its own.
///
/// `Builder` is `Send` and `Sync` (on `wasm32-unknown-unknown` it is neither, as its
/// [`notify`](Self::notify) function need not be), and not `Clone`: it may hold the function
/// [`custom`](Self::custom) was given, which runs once.
///
/// # Examples
///
/// ```no_run
/// use std::sync::mpsc;
/// use std::time::Duration;
/// use tutti_midi_os::Builder;
///
/// # fn main() -> Result<(), tutti_midi_os::Error> {
/// let (wake, woken) = mpsc::sync_channel(1);
/// let client = Builder::new()
///     .name("my synth")
///     .event_capacity(1024)
///     .list_interval(Duration::from_millis(500))
///     // Called on the thread that delivered: it must not block, so it only signals.
///     .notify(move || {
///         let _ = wake.try_send(());
///     })
///     .open()?;
/// woken.recv().unwrap();
/// while let Some(event) = client.next_event() {
///     println!("{event:?}");
/// }
/// # Ok(())
/// # }
/// ```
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
    /// The largest [`event_capacity`](Self::event_capacity): about a million events, which takes some
    /// hundreds of megabytes for a queue of [`Port`](crate::Port)s.
    pub const MAX_EVENT_CAPACITY: usize = 1_048_576;

    /// The largest [`scheduled_capacity`](Self::scheduled_capacity).
    pub const MAX_SCHEDULED_CAPACITY: usize = 1_048_576;

    /// The largest [`sysex_capacity`](Self::sysex_capacity): 64 MiB.
    pub const MAX_SYSEX_CAPACITY: usize = 67_108_864;

    /// A builder with every setting at its default.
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

    /// The client's name, shown to other applications. At least one byte and no NUL; on Linux at
    /// most 63 bytes (alsa-lib's limit). The default is the executable's file name without its
    /// extension, else `"midi"`.
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] for a name that breaks these rules.
    pub fn name(mut self, name: &str) -> Self {
        self.name = Some(name.to_owned());
        self
    }

    /// The most events or arrivals each queue holds before it counts the next one lost: one queue
    /// for the [`Client`]'s events, and one for every [`Input`](crate::Input) and
    /// [`VirtualEndpoint`](crate::VirtualEndpoint). At least 1 and at most
    /// [`MAX_EVENT_CAPACITY`](Self::MAX_EVENT_CAPACITY). Default 4096.
    ///
    /// Each queue is allocated at its full capacity when it is created, so the default takes about
    /// 100 KiB for an input and about 900 KiB for the client's events.
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] for a value out of range.
    pub fn event_capacity(mut self, events: usize) -> Self {
        self.event_capacity = events;
        self
    }

    /// The most packets one [`Output`](crate::Output) keeps for
    /// [`send_at`](crate::Output::send_at) until their time comes. At least 1 and at most
    /// [`MAX_SCHEDULED_CAPACITY`](Self::MAX_SCHEDULED_CAPACITY). Default 1024.
    ///
    /// WinMM, Core MIDI and Windows MIDI Services use it: this crate counts the packets that are
    /// ahead of the clock and refuses a `send_at` that would pass the capacity. ALSA keeps the
    /// packets in the kernel's output pool and the browser keeps them for Web MIDI, each within its
    /// own limits, so it does not apply there.
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] for a value out of range.
    pub fn scheduled_capacity(mut self, packets: usize) -> Self {
        self.scheduled_capacity = packets;
        self
    }

    /// The most bytes of one System Exclusive message this crate assembles for a backend that
    /// speaks MIDI 1.0 bytes (WinMM, Web MIDI); a longer one is dropped whole and counted. At
    /// least 1 and at most [`MAX_SYSEX_CAPACITY`](Self::MAX_SYSEX_CAPACITY). Default 65 536. The
    /// other backends ignore it: they carry System Exclusive as UMP.
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] for a value out of range.
    pub fn sysex_capacity(mut self, bytes: usize) -> Self {
        self.sysex_capacity = bytes;
        self
    }

    /// How often WinMM, whose operating system gives no notice of a change, lists the ports again.
    /// Non-zero. Default one second. The other backends ignore it: the system tells them of every
    /// change.
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] for zero.
    pub fn list_interval(mut self, interval: Duration) -> Self {
        self.list_interval = interval;
        self
    }

    /// How long the operating system's MIDI service may take to start. Non-zero. Default 30
    /// seconds; starting a stopped Windows MIDI Services took a little over ten seconds on Windows
    /// 11 25H2 (Preview 15).
    ///
    /// - Windows MIDI Services: the time to start the service if it is stopped.
    /// - Core MIDI: the time to retry making the client while the MIDI server starts.
    /// - The other backends ignore it. Web MIDI may be waiting for the user's permission, which
    ///   this does not bound.
    ///
    /// If the start takes longer, the client ends with [`Error::TimedOut`], which
    /// [`Client::error`] returns and the [`notify`](Self::notify) function reports. The call to
    /// the operating system cannot be cancelled: [`Client::close`] and dropping the client wait for
    /// it for at most [`close_timeout`](Self::close_timeout), then leave it on its thread.
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] for zero.
    pub fn start_timeout(mut self, timeout: Duration) -> Self {
        self.start_timeout = timeout;
        self
    }

    /// How long [`Client::publish`] retries each step on Core MIDI while the system refuses it
    /// (`kMIDINotPermitted`); the call blocks the calling thread meanwhile. Non-zero. Default 2
    /// seconds. The other backends ignore it.
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] for zero.
    pub fn publish_timeout(mut self, timeout: Duration) -> Self {
        self.publish_timeout = timeout;
        self
    }

    /// How long [`Output::close`](crate::Output::close), [`Input::close`](crate::Input::close) and
    /// [`VirtualEndpoint::close`](crate::VirtualEndpoint::close) wait: an output for the packets it
    /// scheduled with [`send_at`](crate::Output::send_at) to be delivered, an input for the system
    /// to release the port (on WinMM an input, for each of three steps, and an output twice: the
    /// scheduled packets, then the release). A wait that reaches the bound ends with
    /// [`Error::TimedOut`]. Non-zero. Default 5 seconds.
    ///
    /// [`open`](Self::open) returns [`Error::InvalidInput`] for zero.
    pub fn close_timeout(mut self, timeout: Duration) -> Self {
        self.close_timeout = timeout;
        self
    }

    /// Whether Web MIDI may send and receive System Exclusive messages (`MIDIOptions.sysex`).
    /// Default `true`. Other backends ignore it.
    ///
    /// Without it the browser refuses a System Exclusive message on a send, and the output counts it
    /// lost. With it the browser may ask the user for permission when [`open`](Self::open) starts
    /// the request, and the answer takes as long as the user does:
    /// [`start_timeout`](Self::start_timeout) does not bound it.
    pub fn sysex(mut self, enabled: bool) -> Self {
        self.sysex = enabled;
        self
    }

    /// Sets a function the crate calls when something may be ready to read: after an event is
    /// queued on the [`Client`], after an arrival is queued on an [`Input`](crate::Input) or
    /// [`VirtualEndpoint`](crate::VirtualEndpoint), and when the client or one of its handles ends
    /// with an error. Use it to wake the thread that calls `next_event` instead of polling.
    ///
    /// The function takes no argument, may run on any thread, and must not block: signal a channel
    /// or wake a task. It is called with none of this crate's locks taken, so it may call the
    /// client. It runs at most once per batch of deliveries, and may run when there is nothing to
    /// read. It is not called for data you send, but it is called when a send fails for good (a
    /// [`send_at`](crate::Output::send_at) the system refuses).
    ///
    /// If it panics, the panic is caught and the client, or the input it was called for, ends with
    /// [`Error::Panicked`] (the [`custom`](crate::custom) module has the table). After the client
    /// closes or ends with an error the function is dropped and never called again.
    ///
    /// On `wasm32-unknown-unknown` nothing crosses threads, so the function need only be `'static`
    /// and may hold the page's own objects; `Builder` is then neither `Send` nor `Sync`.
    pub fn notify(mut self, notify: impl Fn() + WasmNotSendSync + 'static) -> Self {
        self.notify = Some(Notify::new(notify));
        self
    }

    /// Opens the client on a backend outside this crate: `open` is called once, with the
    /// [`Context`] the backend reaches the client's shared state through, and makes the backend.
    /// See the [`custom`](crate::custom) module for what a backend is and for an example.
    ///
    /// `open` runs inside [`open`](Self::open), after the settings are checked, on the calling
    /// thread. An error it returns is [`Builder::open`]'s. Choosing a backend with
    /// [`backend`](Self::backend) as well is [`Error::InvalidInput`] at `open`.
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
    /// It returns at once. A step that can wait, such as the start of the operating system's
    /// service, finishes on the thread of this crate. When it succeeds the client queues
    /// [`Event::Ready`](crate::Event::Ready); when it fails, or does not finish within
    /// [`start_timeout`](Self::start_timeout), the client ends with an error you read from
    /// [`Client::error`], and the [`notify`](Self::notify) function is called.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidInput`] for a setting out of range, naming it, and for a
    ///   [`backend`](Self::backend) chosen together with a [`custom`](Self::custom) one.
    /// - [`Error::Unsupported`] for a target with no backend, a Linux build without alsa-lib 1.2.13
    ///   or newer, and on Windows a backend whose cargo feature is off, or neither on.
    /// - [`Error::Unavailable`], [`Error::PermissionDenied`] or [`Error::Os`] where the operating system
    ///   refuses the first call.
    /// - [`Error::ResourceBusy`] on macOS when the process already has a `Client`.
    /// - [`Error::Thread`] if the operating system refuses the thread.
    /// - What the function given to [`custom`](Self::custom) returns.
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
