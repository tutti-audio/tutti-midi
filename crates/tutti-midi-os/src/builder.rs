//! [`Builder`]: the settings of a [`Client`], with documented defaults, checked when it opens.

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

/// The settings of a [`Client`], and the call that opens it: a `Builder` holds what you give it
/// as plain `std` types (a `&str`, a `Duration`, integers), and [`open`](Self::open) checks them
/// all. A setting out of range is [`Error::InvalidInput`], which names the setting and its range.
///
/// [`Client::open`] is the shortcut for `Builder::new().open()`. Every setting has a default,
/// which is this crate's choice where the operating system gives no figure.
///
/// `Builder` is `Send` and `Sync` (on `wasm32-unknown-unknown` it is neither, as its
/// [`notify`](Self::notify) hook need not be), and not `Clone`: it may hold the function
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
    /// The largest [`event_capacity`](Self::event_capacity): about a million events, which a queue
    /// of `Port`s makes some hundreds of megabytes.
    pub const MAX_EVENT_CAPACITY: usize = 1_048_576;

    /// The largest [`scheduled_capacity`](Self::scheduled_capacity).
    pub const MAX_SCHEDULED_CAPACITY: usize = 1_048_576;

    /// The largest [`sysex_capacity`](Self::sysex_capacity): 64 MiB.
    pub const MAX_SYSEX_CAPACITY: usize = 67_108_864;

    /// A builder with every default.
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
    pub fn name(mut self, name: &str) -> Self {
        self.name = Some(name.to_owned());
        self
    }

    /// The most events or arrivals each queue holds before it counts the next one lost: one queue
    /// for the [`Client`]'s events, and one for every [`Input`](crate::Input) and
    /// [`VirtualEndpoint`](crate::VirtualEndpoint). At least 1 and at most
    /// [`MAX_EVENT_CAPACITY`](Self::MAX_EVENT_CAPACITY). Default 4096.
    ///
    /// A queue is made with room for its capacity: at the default, about 100 KiB for an input's
    /// arrivals and about 900 KiB for the client's events (a `Port` is large).
    pub fn event_capacity(mut self, events: usize) -> Self {
        self.event_capacity = events;
        self
    }

    /// The most packets one [`Output`](crate::Output) holds for
    /// [`send_at`](crate::Output::send_at). At least 1 and at most
    /// [`MAX_SCHEDULED_CAPACITY`](Self::MAX_SCHEDULED_CAPACITY). Default 1024. Where this crate
    /// holds the packets (WinMM, whose driver takes no time on a send) it holds that many; where the
    /// operating system holds them (Core MIDI, Windows MIDI Services) this crate counts the packets
    /// ahead of the clock and refuses a call that would pass the capacity, as the system may before.
    ///
    /// ALSA's queue holds the packets within the kernel's output pool, so this does not bind there.
    pub fn scheduled_capacity(mut self, packets: usize) -> Self {
        self.scheduled_capacity = packets;
        self
    }

    /// The most bytes of one System Exclusive message this crate assembles for a backend that
    /// speaks MIDI 1.0 bytes (WinMM, Web MIDI); a longer one is dropped whole and counted. At
    /// least 1 and at most [`MAX_SYSEX_CAPACITY`](Self::MAX_SYSEX_CAPACITY). Default 65 536. Ignored by the other backends, which carry System Exclusive as UMP.
    pub fn sysex_capacity(mut self, bytes: usize) -> Self {
        self.sysex_capacity = bytes;
        self
    }

    /// How often a backend whose operating system gives no notice of a change lists the ports
    /// again (WinMM). Non-zero. Default one second.
    /// Ignored by the other backends, which announce every change.
    pub fn list_interval(mut self, interval: Duration) -> Self {
        self.list_interval = interval;
        self
    }

    /// How long the start of the system's MIDI service may take, from [`open`](Self::open) to the
    /// service being started: Windows MIDI Services starts the service if it is stopped, and Core
    /// MIDI retries the client creation while its server starts. Non-zero. Default 30 seconds, which
    /// is this crate's choice: starting a stopped Windows MIDI Services took a little over ten
    /// seconds where it was measured (Windows 11 25H2, Preview 15). Past the bound the client ends with [`Error::TimedOut`], reported by
    /// [`Client::error`] and the [`notify`](Self::notify) hook at once; [`Client::close`] and the
    /// drop of the client still wait until the start's call of the system returns. Ignored by the other backends.
    ///
    /// A start cannot be cancelled once it is in the system's call: on Windows the call waits for the
    /// Service Control Manager, which bounds a service start itself, and a client that is closed or
    /// dropped while it waits is joined after the call returns.
    ///
    /// On Core MIDI it bounds the retries of the client's creation while the MIDI server starts. Web
    /// MIDI ignores it: the browser may be waiting for the user.
    pub fn start_timeout(mut self, timeout: Duration) -> Self {
        self.start_timeout = timeout;
        self
    }

    /// How long each step of [`Client::publish`] is retried on Core MIDI while the system refuses
    /// it (`kMIDINotPermitted`), which blocks the calling thread. Non-zero. Default 2 seconds. Ignored by
    /// the other backends.
    pub fn publish_timeout(mut self, timeout: Duration) -> Self {
        self.publish_timeout = timeout;
        self
    }

    /// How long [`Output::close`](crate::Output::close), [`Input::close`](crate::Input::close) and
    /// [`VirtualEndpoint::close`](crate::VirtualEndpoint::close) wait: an output for the packets it
    /// scheduled with [`send_at`](crate::Output::send_at) to be delivered, an input for the system
    /// to be let go (on WinMM, for each of three steps). A wait that reaches the bound ends with
    /// [`Error::TimedOut`]. Non-zero. Default 5 seconds.
    pub fn close_timeout(mut self, timeout: Duration) -> Self {
        self.close_timeout = timeout;
        self
    }

    /// Whether System Exclusive messages are allowed, for Web MIDI, which asks the user for it
    /// (`MIDIOptions.sysex`). Default `true`. Ignored off the web.
    ///
    /// Without it the browser refuses a System Exclusive message on a send, and the output counts it
    /// lost; with it the browser may ask the user for permission when [`open`](Self::open) starts the
    /// request, and the user's answer takes as long as the user does: [`start_timeout`](Self::start_timeout)
    /// does not bound it.
    pub fn sysex(mut self, enabled: bool) -> Self {
        self.sysex = enabled;
        self
    }

    /// A hook the crate calls, with no payload, after it queued an arrival on an
    /// [`Input`](crate::Input) or [`VirtualEndpoint`](crate::VirtualEndpoint) or an event on the [`Client`],
    /// and when the client or a handle ends on an error: the way to wake the thread that reads,
    /// instead of polling.
    ///
    /// It is called on whichever thread delivered, with no lock of this crate or of a backend's
    /// held, at most once per delivered batch (some calls find nothing), so it may call the
    /// client. It must not block: it should signal a channel or wake a thread. A hook that panics is
    /// contained and ends what called it with [`Error::Panicked`] (the client, or the input the
    /// system delivered to; the table is in the [`custom`](crate::custom) module). It is not called
    /// for the data a call of this API sends, but it is for what ends a handle, which can be found in
    /// a call (a `send_at` the system refuses for good). Once the client has closed or ended, no hook
    /// is called and the hook is dropped.
    ///
    /// The hook is `Send` and `Sync` on every target but `wasm32-unknown-unknown`, where nothing
    /// crosses threads and it needs only `'static`: it may hold the page's own objects. On the web
    /// [`Builder`] is therefore neither `Send` nor `Sync`.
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
    /// It returns at once: a step that can wait finishes on the crate's thread, and its outcome
    /// reaches you as [`Event::Ready`](crate::Event::Ready), or as [`Client::error`] and a call of
    /// the [`notify`](Self::notify) hook; a start that has not finished within
    /// [`start_timeout`](Self::start_timeout) ends the client with [`Error::TimedOut`].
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
